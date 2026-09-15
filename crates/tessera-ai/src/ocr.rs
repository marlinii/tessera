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
use tessera_core::{NewOcrRegion, OcrStore, PhotoId, PhotoStore, Result, SensitivityTier};

/// Reads text out of an image. The production implementation is an OCR model
/// (ocrs-class, pure Rust on CPU); providers are swappable per spec §12.
pub trait OcrReader {
    /// The OCR-pass revision. Bumping it marks previous scans stale, so a
    /// stronger model re-reads the whole library with no re-ingest.
    fn pass_version(&self) -> i64 {
        1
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

/// A page-of-text photo (screenshot, scanned document) is document-like even
/// without a marker keyword.
const DOCUMENT_REGION_COUNT: usize = 12;

/// Whether recognized text marks the photo as `sensitive` (spec §9.1):
/// an ID/document keyword, or enough dense text to be a document page.
/// Conservative on purpose — false negatives are recoverable (the user can
/// tier manually); silent misclassification into shareable is not.
pub fn looks_sensitive(regions: &[NewOcrRegion]) -> bool {
    if regions.len() >= DOCUMENT_REGION_COUNT {
        return true;
    }
    let joined = regions
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    SENSITIVE_MARKERS.iter().any(|m| joined.contains(m))
}

/// What one run of the OCR pass did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OcrReport {
    /// Photos scanned (including those with no text).
    pub scanned: u64,
    /// Photos where at least one text region was found.
    pub with_text: u64,
    /// Photos auto-promoted to the `sensitive` tier.
    pub tiered_sensitive: u64,
}

/// Ties an [`OcrReader`] to a store that is both a [`PhotoStore`] and an
/// [`OcrStore`]: it runs the OCR pass over photos without an up-to-date scan.
/// `R` may be a trait object (`dyn OcrReader`), so the daemon can hold a
/// boxed reader chosen at runtime.
pub struct OcrIndex<'a, R: ?Sized, S> {
    reader: &'a R,
    store: &'a S,
}

impl<'a, R, S> OcrIndex<'a, R, S>
where
    R: OcrReader + ?Sized,
    S: PhotoStore + OcrStore,
{
    /// Create an OCR pass over `reader` and `store`.
    pub fn new(reader: &'a R, store: &'a S) -> Self {
        Self { reader, store }
    }

    /// Photos still needing a scan at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_needing_ocr(self.reader.pass_version(), usize::MAX)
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
        let mut report = OcrReport::default();
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let Ok(image) = tessera_index::decode::open(Path::new(&photo.file_path)) else {
                continue;
            };
            let regions = self.reader.read_text(Path::new(&photo.file_path), &image)?;
            self.store.put_ocr(id, version, &regions)?;
            report.scanned += 1;
            if regions.is_empty() {
                continue;
            }
            report.with_text += 1;
            on_text(id, &regions);
            // Auto-tiering only ever promotes the default tier; a tier the
            // user set (or a vault) is never touched.
            if photo.sensitivity_tier == SensitivityTier::Personal && looks_sensitive(&regions) {
                self.store.set_sensitivity(id, SensitivityTier::Sensitive)?;
                report.tiered_sensitive += 1;
            }
        }
        Ok(report)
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
    fn sensitivity_heuristic() {
        // Marker keywords promote…
        assert!(looks_sensitive(&regions(&["PASSPORT", "No. 12345"])));
        assert!(looks_sensitive(&regions(&["Bank Statement March"])));
        // …dense pages of text promote…
        let page: Vec<String> = (0..12).map(|i| format!("line {i}")).collect();
        let page: Vec<NewOcrRegion> = page.iter().map(NewOcrRegion::text).collect();
        assert!(looks_sensitive(&page));
        // …ordinary field text does not.
        assert!(!looks_sensitive(&regions(&["TX-4471", "POLE 12"])));
        assert!(!looks_sensitive(&[]));
    }
}
