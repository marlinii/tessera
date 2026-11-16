//! The OCR provider seam, a deterministic mock, the sensitivity heuristic,
//! and the OCR pass (spec §6 Pass 2 — deep scan).
//!
//! Recognized text flows into `ocr_text` (and from there into FTS), so signs,
//! documents, and equipment tags become keyword-searchable. The pass also
//! applies **sensitivity auto-tiering** (spec §9.1): photos whose text looks
//! like a document or ID are promoted from `personal` to `sensitive` — never
//! the other way, and never over a tier the user already chose.

use std::path::Path;

use image::DynamicImage;
use tessera_core::{
    NewOcrRegion, OcrStore, PhotoId, PhotoStore, PlaceReading, PlaceSource, Result, SensitivityTier,
};

/// Reads text out of an image. The production implementation is an OCR model
/// (ocrs-class, pure Rust on CPU); providers are swappable per spec §12.
pub trait OcrReader {
    /// What produced these facts — `"ocrs"`, `"mock"`, a model id.
    ///
    /// Required, and deliberately not defaulted: the library redoes a pass
    /// whose provider changed, which only works if every provider says who it
    /// is. A name beginning with `mock` marks a stand-in, so the library can
    /// say so rather than presenting its output as the real thing
    /// ([`crate::is_stand_in`]).
    fn provider(&self) -> &str;

    /// The OCR-pass revision. Bumping it marks previous scans stale, so a
    /// stronger model — or a stricter filter on what counts as text — re-reads
    /// the whole library with no re-ingest.
    ///
    /// v2: implausibly short fragments are no longer stored, and a photo is
    /// only a "document" when it carries a page's worth of text.
    fn pass_version(&self) -> i64 {
        2
    }

    /// Recognize text regions in an image, in reading order.
    ///
    /// `path` accompanies the decoded pixels so lightweight implementations
    /// (and the mock) can work without a full OCR stack.
    fn read_text(&self, path: &Path, image: &DynamicImage) -> Result<Vec<NewOcrRegion>>;
}

/// A deterministic, weight-free reader that "recognizes" any `[BRACKETED]`
/// segments in the file name (e.g. `pole [TX-4471].jpg` → `TX-4471`).
///
/// This is **not** a real OCR model — it exists so the OCR → store → FTS →
/// tiering pipeline can be verified end-to-end without model downloads. Swap
/// in an ocrs-class reader for real recognition.
#[derive(Clone, Debug, Default)]
pub struct MockOcrReader;

impl MockOcrReader {
    /// Create a mock reader.
    pub fn new() -> Self {
        Self
    }
}

impl OcrReader for MockOcrReader {
    fn provider(&self) -> &str {
        "mock-ocr"
    }

    fn read_text(&self, path: &Path, _image: &DynamicImage) -> Result<Vec<NewOcrRegion>> {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let mut out = Vec::new();
        let mut rest = name;
        while let Some(open) = rest.find('[') {
            let Some(close) = rest[open + 1..].find(']') else {
                break;
            };
            let text = rest[open + 1..open + 1 + close].trim();
            if !text.is_empty() {
                out.push(NewOcrRegion::text(text));
            }
            rest = &rest[open + 1 + close + 1..];
        }
        Ok(out)
    }
}

/// Text fragments that mark a photo as a document/ID (spec §9.1 auto-tiering).
/// Matched case-insensitively against the recognized text.
const SENSITIVE_MARKERS: &[&str] = &[
    "ssn",
    "social security",
    "passport",
    "driver license",
    "driver's license",
    "date of birth",
    "account number",
    "routing number",
    "invoice",
    "statement",
    "prescription",
    "diagnosis",
    "medical record",
    "confidential",
];

/// A page of text is a page of text: many lines *and* a lot of characters.
///
/// Both numbers are measured, not guessed. Run against a real library of 831
/// outdoor field photos — each carrying a burnt-in overlay of address, date
/// and coordinates — the densest photo held 30 lines and 328 characters. The
/// old rule (12 regions, counted before any filtering) marked **every single
/// photo sensitive**, which does not protect anything; it teaches the owner
/// that the tier means nothing.
const DOCUMENT_LINES: usize = 20;

/// …and this much text with it. Comfortably above a photographed sign or an
/// overlay, comfortably below any real page.
const DOCUMENT_CHARS: usize = 400;

/// Shorter than this, a "line" of recognized text is noise. A detector run
/// over foliage, wood grain and sky finds text-like texture everywhere: on
/// that same real library, 69% of everything it read was one or two
/// characters, and none of it meant anything.
const MIN_TEXT_LEN: usize = 3;

/// Whether a line of recognized text is worth keeping.
///
/// Text detectors hallucinate on natural texture, and what they hallucinate is
/// short: single letters, stray punctuation, two-character fragments. Dropping
/// those before they are stored keeps them out of full-text search, out of the
/// sensitivity heuristic, and out of what an agent reads back.
pub fn plausible(text: &str) -> bool {
    let text = text.trim();
    text.chars().count() >= MIN_TEXT_LEN && text.chars().any(char::is_alphanumeric)
}

/// Whether recognized text marks the photo as `sensitive` (spec §9.1):
/// an ID/document keyword, or a genuine page of text.
///
/// Conservative on purpose — false negatives are recoverable (the owner can
/// tier manually); marking a whole library sensitive is not, because a tier
/// that applies to everything protects nothing.
pub fn looks_sensitive(regions: &[NewOcrRegion]) -> bool {
    let lines: Vec<&str> = regions
        .iter()
        .map(|r| r.text.trim())
        .filter(|t| plausible(t))
        .collect();
    let characters: usize = lines.iter().map(|t| t.chars().count()).sum();
    if lines.len() >= DOCUMENT_LINES && characters >= DOCUMENT_CHARS {
        return true;
    }
    let joined = lines.join(" ").to_lowercase();
    SENSITIVE_MARKERS.iter().any(|m| joined.contains(m))
}

/// What one run of the OCR pass did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OcrReport {
    /// How many photos this run claimed from the backlog.
    ///
    /// The scheduler needs this and nothing else to know whether there is
    /// work left: a run that took fewer than it asked for has emptied the
    /// queue. Counting the backlog instead cost 97 ms a time, twelve times a
    /// batch, at fifty thousand photos — more than the work it was pacing.
    pub taken: u64,
    /// Photos scanned (including those with no text).
    pub scanned: u64,
    /// Photos where at least one text region was found.
    pub with_text: u64,
    /// Photos auto-promoted to the `sensitive` tier.
    pub tiered_sensitive: u64,
    /// Photos whose place was read off their own face.
    pub placed: u64,
}

/// Ties an [`OcrReader`] to a store that is both a [`PhotoStore`] and an
/// [`OcrStore`]: it runs the OCR pass over photos without an up-to-date scan.
/// `R` may be a trait object (`dyn OcrReader`), so the daemon can hold a
/// boxed reader chosen at runtime.
pub struct OcrIndex<'a, R: ?Sized, S> {
    reader: &'a R,
    store: &'a S,
    before: Option<&'a dyn Fn(PhotoId)>,
}

impl<'a, R, S> OcrIndex<'a, R, S>
where
    R: OcrReader + ?Sized,
    S: PhotoStore + OcrStore + tessera_core::BrainStore,
{
    /// Create an OCR pass over `reader` and `store`.
    pub fn new(reader: &'a R, store: &'a S) -> Self {
        Self {
            reader,
            store,
            before: None,
        }
    }

    /// Call `before` with each photo just before it is handed to the
    /// provider — which, for a brain off this computer, is the moment it
    /// leaves. The daemon records it there (spec §12: every photo sent is
    /// logged).
    pub fn sending(mut self, before: &'a dyn Fn(PhotoId)) -> Self {
        self.before = Some(before);
        self
    }

    /// Photos still needing a scan at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_needing_ocr(self.reader.pass_version(), usize::MAX)
    }
    /// How many that is, without listing them.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_needing_ocr(self.reader.pass_version())
    }

    /// Scan up to `batch` pending photos. Files that can't be decoded are
    /// skipped (they'll retry next pass). Returns what happened.
    pub fn index_pending(&self, batch: usize) -> Result<OcrReport> {
        self.index_pending_with(batch, |_, _| {})
    }

    /// Like [`OcrIndex::index_pending`], invoking `on_text` for each photo
    /// where text was found (for progress reporting).
    pub fn index_pending_with(
        &self,
        batch: usize,
        mut on_text: impl FnMut(PhotoId, &[NewOcrRegion]),
    ) -> Result<OcrReport> {
        let version = self.reader.pass_version();
        let ids = self.store.photos_needing_ocr(version, batch)?;
        let mut report = OcrReport {
            taken: ids.len() as u64,
            ..OcrReport::default()
        };
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let Ok(image) = tessera_index::decode::open(Path::new(&photo.file_path)) else {
                continue;
            };
            if let Some(before) = self.before {
                before(id);
            }
            let mut regions = self.reader.read_text(Path::new(&photo.file_path), &image)?;
            // Filter before storing: junk that reaches the store reaches
            // full-text search, and there is no taking it back out.
            regions.retain(|r| plausible(&r.text));
            self.store.put_ocr(id, version, &regions)?;
            report.scanned += 1;
            if regions.is_empty() {
                continue;
            }
            report.with_text += 1;
            if self.read_place_off_the_photo(id, &regions)? {
                report.placed += 1;
            }
            on_text(id, &regions);
            // Auto-tiering only ever promotes the default tier; a tier the
            // user set (or a vault) is never touched — nor one they set back
            // to the default themselves.
            if photo.sensitivity_tier == SensitivityTier::Personal
                && looks_sensitive(&regions)
                && !tessera_core::store::owner_tiered(self.store, id)?
            {
                self.store.set_sensitivity(id, SensitivityTier::Sensitive)?;
                report.tiered_sensitive += 1;
            }
        }
        Ok(report)
    }

    /// Take the place from the address the capture app burnt into the frame.
    ///
    /// The bundled geocoder knows cities of 15,000 and up and will not name a
    /// place more than 50 km away, which is right — a wrong name is worse than
    /// none. It also means that on rural work it names nothing, while the
    /// photo itself is carrying the town, the county and the state in the
    /// corner. Measured on the field library: the geocoder named no place at
    /// all for any of the first eight frames; the stamp gave a full address
    /// for six of them.
    ///
    /// The stamp wins where both have an answer. It was written by the device
    /// that was standing there, from a geocoder with the whole world in it,
    /// and the library's own is a 34,000-city list. Which source spoke is
    /// stored either way, so the owner can weigh the name rather than take it.
    ///
    /// Coordinates are never taken from the stamp — the recogniser drops
    /// decimal points and turns 3 into 8. The EXIF remains where the photo was
    /// taken; this only ever supplies its name.
    fn read_place_off_the_photo(&self, id: PhotoId, regions: &[NewOcrRegion]) -> Result<bool> {
        let lines: Vec<tessera_index::overlay::Line<'_>> = regions
            .iter()
            .filter_map(|r| tessera_index::overlay::Line::from_region(&r.text, r.bbox.as_deref()))
            .collect();
        let Some(place) = tessera_index::overlay::read_place(&lines) else {
            return Ok(false);
        };
        self.store.put_place_reading(
            id,
            &PlaceReading {
                town: place.town.clone(),
                county: place.county.clone(),
                state: place.state.to_string(),
            },
        )?;
        let mut location = self.store.get_location(id)?.unwrap_or_default();
        location.place_name = Some(place.town);
        location.admin_area = Some(admin_area(place.county.as_deref(), place.state));
        location.country = Some("United States".to_string());
        location.place_source = Some(PlaceSource::Photo);
        self.store.set_location(id, &location)?;
        Ok(true)
    }

    /// Re-spell every place read off a photo by the photos taken around it.
    ///
    /// The recogniser gets about one address in five wrong, and never the
    /// same way twice, so a misreading is outvoted by its neighbours — see
    /// [`tessera_index::overlay::corroborate`] for the rules and what they
    /// were measured on. Always works from what was read, never from an
    /// earlier correction, so running it again changes nothing and a photo
    /// whose neighbours are deleted goes back to its own reading.
    ///
    /// Returns how many photos were re-filed.
    pub fn corroborate_places(&self) -> Result<u64> {
        let stored = self.store.place_readings()?;
        let sightings: Vec<tessera_index::overlay::Sighting<'_>> = stored
            .iter()
            .map(|s| tessera_index::overlay::Sighting {
                town: &s.reading.town,
                county: s.reading.county.as_deref(),
                state: &s.reading.state,
                at: s.at,
            })
            .collect();
        let agreed = tessera_index::overlay::corroborate(&sightings);
        let mut refiled = 0;
        for (s, a) in stored.iter().zip(agreed) {
            let area = admin_area(a.county.as_deref(), &s.reading.state);
            if s.place_name.as_deref() == Some(a.town.as_str())
                && s.admin_area.as_deref() == Some(area.as_str())
            {
                continue;
            }
            let mut location = self.store.get_location(s.photo_id)?.unwrap_or_default();
            location.place_name = Some(a.town);
            location.admin_area = Some(area);
            self.store.set_location(s.photo_id, &location)?;
            refiled += 1;
        }
        Ok(refiled)
    }
}

/// How a stamped address is filed: `{county} County, {state}`, or the state
/// alone when the stamp carried no county.
fn admin_area(county: Option<&str>, state: &str) -> String {
    match county {
        Some(county) => format!("{county} County, {state}"),
        None => state.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regions(texts: &[&str]) -> Vec<NewOcrRegion> {
        texts.iter().map(|t| NewOcrRegion::text(*t)).collect()
    }

    #[test]
    fn mock_reads_bracketed_segments() {
        let mock = MockOcrReader::new();
        let img = DynamicImage::new_rgb8(1, 1);
        let out = mock
            .read_text(Path::new("/x/pole [TX-4471] [SPAN 220].jpg"), &img)
            .unwrap();
        let texts: Vec<&str> = out.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["TX-4471", "SPAN 220"]);
        assert!(mock
            .read_text(Path::new("/x/plain.jpg"), &img)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn implausibly_short_fragments_are_not_text() {
        // What a detector reads off foliage, wood grain and sky.
        for junk in ["", " ", "O", "?s", "  ", "!!"] {
            assert!(!plausible(junk), "{junk:?} should not count as text");
        }
        // What a person would actually search for.
        for real in ["TX-4471", "POLE 12", "299 Buddie Avenue", "AT&T"] {
            assert!(plausible(real), "{real:?} should count as text");
        }
    }

    #[test]
    fn sensitivity_heuristic() {
        // Marker keywords promote, however little text there is…
        assert!(looks_sensitive(&regions(&["PASSPORT", "No. 12345"])));
        assert!(looks_sensitive(&regions(&["Bank Statement March"])));

        // …a real page of text promotes…
        let page: Vec<String> = (0..24)
            .map(|i| format!("this is line {i} of a printed page of text"))
            .collect();
        let page: Vec<NewOcrRegion> = page.iter().map(NewOcrRegion::text).collect();
        assert!(looks_sensitive(&page));

        // …ordinary field text does not…
        assert!(!looks_sensitive(&regions(&["TX-4471", "POLE 12"])));
        assert!(!looks_sensitive(&[]));

        // …and neither does the burnt-in overlay a field-capture app writes
        // across a photo. This is the case that mattered: measured against a
        // real library, the densest such overlay ran to 30 lines and 328
        // characters, and the old rule marked all 831 photos sensitive.
        let mut overlay: Vec<String> = vec![
            "MAW".into(),
            "Index number 333".into(),
            "Jul 1, 2026 12:23:03 PM".into(),
            "38.768438202 -90.324278790".into(),
            "299 Buddie Avenue".into(),
            "St. Louis County, Missouri".into(),
        ];
        // …plus the street labels read out of the map inset the app draws in
        // the corner, which is how these photos reach twenty-odd lines while
        // carrying only a couple of hundred characters.
        overlay.extend(
            [
                "Goll Ave",
                "Moran Dr",
                "Willams",
                "Brac Dr",
                "Beck",
                "Kellner",
                "First",
                "Assembly",
                "Church",
                "Ferguson",
                "Google",
                "Dunbar",
                "Partridge",
                "Lake Dr",
                "Route 157",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        let overlay: Vec<NewOcrRegion> = overlay.iter().map(NewOcrRegion::text).collect();
        assert!(
            overlay.len() >= DOCUMENT_LINES,
            "the overlay has plenty of lines…"
        );
        let characters: usize = overlay.iter().map(|r| r.text.chars().count()).sum();
        assert!(
            characters < DOCUMENT_CHARS,
            "…but not a page's worth of text"
        );
        assert!(
            !looks_sensitive(&overlay),
            "…but a photo with an overlay is not a document"
        );
    }
}
