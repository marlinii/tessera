//! The captioning provider seam, a deterministic mock, and the caption pass
//! (spec §6 Pass 3 — VLM narrative).

use image::DynamicImage;
use tessera_core::{CaptionStore, PhotoId, PhotoStore, Result};

/// Produces a natural-language description of an image. The production
/// implementation is a VLM (Moondream-class on the CPU floor, Qwen2-VL-class on
/// GPU, cloud opt-in — spec §6 Pass 3); providers are swappable per spec §12.
pub trait Captioner {
    /// A stable identifier that namespaces this model's stored captions.
    fn model_id(&self) -> &str;

    /// The caption-pass revision. Bumping it marks previously written captions
    /// stale, so the pass re-runs over the whole library with no re-ingest.
    fn pass_version(&self) -> i64 {
        1
    }

    /// Describe an image.
    fn caption(&self, image: &DynamicImage) -> Result<String>;
}

/// A deterministic, weight-free captioner that names the image's dominant
/// colour (e.g. `"a solid red image"`).
///
/// This is **not** a real vision-language model — it exists so the caption →
/// store → FTS pipeline can be verified end-to-end without model downloads.
/// Swap in a Moondream-class captioner for real descriptions.
#[derive(Clone, Debug, Default)]
pub struct MockCaptioner;

impl MockCaptioner {
    /// Create a mock captioner.
    pub fn new() -> Self {
        Self
    }
}

impl Captioner for MockCaptioner {
    fn model_id(&self) -> &str {
        "mock-caption-v1"
    }

    fn caption(&self, image: &DynamicImage) -> Result<String> {
        let [r, g, b] = image.thumbnail(1, 1).to_rgb8().get_pixel(0, 0).0;
        let brightness = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
        let colour = if r > g.saturating_add(32) && r > b.saturating_add(32) {
            "red"
        } else if g > r.saturating_add(32) && g > b.saturating_add(32) {
            "green"
        } else if b > r.saturating_add(32) && b > g.saturating_add(32) {
            "blue"
        } else if brightness > 200 {
            "bright"
        } else if brightness < 56 {
            "dark"
        } else {
            "gray"
        };
        Ok(format!("a solid {colour} image"))
    }
}

/// Ties a [`Captioner`] to a store that is both a [`PhotoStore`] and a
/// [`CaptionStore`]: it runs the caption pass over photos that lack an
/// up-to-date caption. `C` may be a trait object (`dyn Captioner`), so the
/// daemon can hold a boxed captioner chosen at runtime.
pub struct CaptionIndex<'a, C: ?Sized, S> {
    captioner: &'a C,
    store: &'a S,
    before: Option<&'a dyn Fn(PhotoId)>,
}

impl<'a, C, S> CaptionIndex<'a, C, S>
where
    C: Captioner + ?Sized,
    S: PhotoStore + CaptionStore,
{
    /// Create a caption pass over `captioner` and `store`.
    pub fn new(captioner: &'a C, store: &'a S) -> Self {
        Self {
            captioner,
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

    /// Photos still needing this model's caption at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store.photos_needing_caption(
            self.captioner.model_id(),
            self.captioner.pass_version(),
            usize::MAX,
        )
    }
    /// How many that is, without listing them.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_needing_caption(self.captioner.model_id(), self.captioner.pass_version())
    }

    /// Caption up to `batch` photos missing an up-to-date caption; returns how
    /// many were captioned. Files that can't be decoded are skipped.
    pub fn index_pending(&self, batch: usize) -> Result<usize> {
        self.index_pending_with(batch, |_, _| {})
    }

    /// Like [`CaptionIndex::index_pending`], invoking `on_caption` after each
    /// photo is captioned (for progress reporting — captioning is slow).
    pub fn index_pending_with(
        &self,
        batch: usize,
        mut on_caption: impl FnMut(PhotoId, &str),
    ) -> Result<usize> {
        let model = self.captioner.model_id();
        let version = self.captioner.pass_version();
        let ids = self.store.photos_needing_caption(model, version, batch)?;
        let mut captioned = 0;
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            if let Ok(image) = tessera_index::decode::open(std::path::Path::new(&photo.file_path)) {
                if let Some(before) = self.before {
                    before(id);
                }
                let text = self.captioner.caption(&image)?;
                self.store.put_caption(id, model, version, &text)?;
                on_caption(id, &text);
                captioned += 1;
            }
        }
        Ok(captioned)
    }
}
