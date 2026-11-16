//! The object-detection provider seam, a deterministic mock, and the object
//! pass (spec §6 Pass 2 — deep scan).
//!
//! Detected labels land in the `tag` table as `ai` rows (and from there in
//! FTS), so "every photo with a ladder in it" is a plain keyword search.
//! Re-runs replace a photo's AI tags wholesale; user tags are untouchable.

use std::path::Path;

use image::DynamicImage;
use tessera_core::{NewTag, PhotoId, PhotoStore, Result, TagStore};

/// A floor only against providers that emit empty or zero-confidence noise.
///
/// It is deliberately low, because **confidence is the provider's own scale
/// and calibrating it is the provider's job**. A detector reports "how sure am
/// I this object is present"; the embedding tagger reports a share of the
/// probability mass across its whole vocabulary, where a correct, useful label
/// routinely sits near a third. A pass-level bar tuned for the first silently
/// throws away most of the second — which is exactly what it did here until a
/// real photo of a lake came back with no tags at all.
const MIN_CONFIDENCE: f32 = 0.05;

/// Detects objects in an image, producing labeled detections. The production
/// implementation is a YOLO-class model; providers are swappable per spec §12.
pub trait ObjectDetector {
    /// What produced these facts — `"ocrs"`, `"mock"`, a model id.
    ///
    /// Required, and deliberately not defaulted: the library redoes a pass
    /// whose provider changed, which only works if every provider says who it
    /// is. A name beginning with `mock` marks a stand-in, so the library can
    /// say so rather than presenting its output as the real thing
    /// ([`crate::is_stand_in`]).
    fn provider(&self) -> &str;

    /// The object-pass revision. Bumping it marks previous scans stale, so a
    /// stronger model re-detects over the whole library with no re-ingest.
    fn pass_version(&self) -> i64 {
        1
    }

    /// Detect objects, returning `(label, confidence)` pairs.
    ///
    /// `path` accompanies the decoded pixels so lightweight implementations
    /// (and the mock) can work without a model stack.
    fn detect(&self, path: &Path, image: &DynamicImage) -> Result<Vec<NewTag>>;
}

/// A deterministic, weight-free detector that "sees" an object for every
/// `{label}` segment in the file name (e.g. `site {ladder} {truck}.jpg` →
/// two detections at full confidence).
///
/// This is **not** a real object model — it exists so the detect → tag →
/// FTS pipeline can be verified end-to-end without model downloads. Swap in
/// a YOLO-class detector for real labels.
#[derive(Clone, Debug, Default)]
pub struct MockObjectDetector;

impl MockObjectDetector {
    /// Create a mock detector.
    pub fn new() -> Self {
        Self
    }
}

impl ObjectDetector for MockObjectDetector {
    fn provider(&self) -> &str {
        "mock-objects"
    }

    fn detect(&self, path: &Path, _image: &DynamicImage) -> Result<Vec<NewTag>> {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let mut out = Vec::new();
        let mut rest = name;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open + 1..].find('}') else {
                break;
            };
            let label = rest[open + 1..open + 1 + close].trim();
            if !label.is_empty() {
                out.push(NewTag {
                    tag: label.to_string(),
                    confidence: 1.0,
                });
            }
            rest = &rest[open + 1 + close + 1..];
        }
        Ok(out)
    }
}

/// What one run of the object pass did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ObjectReport {
    /// How many photos this run claimed from the backlog.
    ///
    /// The scheduler needs this and nothing else to know whether there is
    /// work left: a run that took fewer than it asked for has emptied the
    /// queue. Counting the backlog instead cost 97 ms a time, twelve times a
    /// batch, at fifty thousand photos — more than the work it was pacing.
    pub taken: u64,
    /// Photos scanned (including those with no detections).
    pub scanned: u64,
    /// Photos where at least one object was detected.
    pub tagged: u64,
    /// Total labels written.
    pub labels: u64,
}

/// Ties an [`ObjectDetector`] to a store that is both a [`PhotoStore`] and a
/// [`TagStore`]: runs detection over photos without an up-to-date scan.
/// `D` may be a trait object.
pub struct ObjectIndex<'a, D: ?Sized, S> {
    detector: &'a D,
    store: &'a S,
    thumbnails: Option<&'a tessera_index::ThumbnailCache>,
    before: Option<&'a dyn Fn(PhotoId)>,
}

impl<'a, D, S> ObjectIndex<'a, D, S>
where
    D: ObjectDetector + ?Sized,
    S: PhotoStore + TagStore,
{
    /// Create the object pass over `detector` and `store`.
    pub fn new(detector: &'a D, store: &'a S) -> Self {
        Self {
            detector,
            store,
            thumbnails: None,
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

    /// Read from thumbnails where they exist.
    ///
    /// Sound for a detector that works from a resized copy anyway — which the
    /// embedding tagger does. A detector that needs full resolution to find
    /// small objects should not be given this.
    pub fn with_thumbnails(mut self, cache: &'a tessera_index::ThumbnailCache) -> Self {
        self.thumbnails = Some(cache);
        self
    }

    /// Photos still needing a scan at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_needing_objects(self.detector.pass_version(), usize::MAX)
    }
    /// How many that is, without listing them.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_needing_objects(self.detector.pass_version())
    }

    /// Detect over up to `batch` pending photos. Files that can't be decoded
    /// are skipped (they'll retry next pass).
    pub fn index_pending(&self, batch: usize) -> Result<ObjectReport> {
        let version = self.detector.pass_version();
        let ids = self.store.photos_needing_objects(version, batch)?;
        let mut report = ObjectReport {
            taken: ids.len() as u64,
            ..ObjectReport::default()
        };
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let small = self
                .thumbnails
                .and_then(|cache| cache.load(&photo.content_hash));
            let image = match small {
                Some(image) => image,
                None => match tessera_index::decode::open(Path::new(&photo.file_path)) {
                    Ok(image) => image,
                    Err(_) => continue,
                },
            };
            if let Some(before) = self.before {
                before(id);
            }
            let mut tags = self.detector.detect(Path::new(&photo.file_path), &image)?;
            tags.retain(|t| t.confidence >= MIN_CONFIDENCE);
            self.store.replace_ai_tags(id, version, &tags)?;
            report.scanned += 1;
            if !tags.is_empty() {
                report.tagged += 1;
                report.labels += tags.len() as u64;
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_sees_braced_labels() {
        let mock = MockObjectDetector::new();
        let img = DynamicImage::new_rgb8(1, 1);
        let out = mock
            .detect(Path::new("/x/site {ladder} {bucket truck}.jpg"), &img)
            .unwrap();
        let labels: Vec<&str> = out.iter().map(|t| t.tag.as_str()).collect();
        assert_eq!(labels, vec!["ladder", "bucket truck"]);
        assert!(mock
            .detect(Path::new("/x/plain.jpg"), &img)
            .unwrap()
            .is_empty());
    }
}
