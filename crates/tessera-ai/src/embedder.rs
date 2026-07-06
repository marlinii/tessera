//! The embedding provider seam and a deterministic mock implementation.

use image::DynamicImage;
use tessera_core::Result;

/// Maps images and text into one shared embedding space, so a text query can be
/// matched against image embeddings by cosine similarity (semantic search, spec
/// §6 Pass 1). The production implementation is a CLIP-class model; a cloud
/// provider can be swapped in per spec §12.
pub trait Embedder {
    /// A stable identifier that namespaces this model's stored vectors.
    fn model_id(&self) -> &str;

    /// The dimensionality of the produced vectors.
    fn dim(&self) -> usize;

    /// Embed an image.
    fn embed_image(&self, image: &DynamicImage) -> Result<Vec<f32>>;

    /// Embed a text query into the same space as [`Embedder::embed_image`].
    fn embed_text(&self, text: &str) -> Result<Vec<f32>>;
}

/// A deterministic, dependency-free embedder over a tiny colour vocabulary
/// (`[red, green, blue, brightness]`).
///
/// This is **not** a real semantic model — it exists so the embed → store →
/// search pipeline can be verified end-to-end without model weights. It does
/// capture a little real structure (a "red" query lands near a red image), which
/// makes it useful in tests and demos. Swap in a CLIP embedder for real semantics.
#[derive(Clone, Debug, Default)]
pub struct MockEmbedder;

impl MockEmbedder {
    /// Create a mock embedder.
    pub fn new() -> Self {
        Self
    }
}

impl Embedder for MockEmbedder {
    fn model_id(&self) -> &str {
        "mock-color-v1"
    }

    fn dim(&self) -> usize {
        4
    }

    fn embed_image(&self, image: &DynamicImage) -> Result<Vec<f32>> {
        // Average colour (image reduced to 1x1) plus overall brightness.
        let pixel = image.thumbnail(1, 1).to_rgb8().get_pixel(0, 0).0;
        let r = f32::from(pixel[0]) / 255.0;
        let g = f32::from(pixel[1]) / 255.0;
        let b = f32::from(pixel[2]) / 255.0;
        Ok(vec![r, g, b, (r + g + b) / 3.0])
    }

    fn embed_text(&self, text: &str) -> Result<Vec<f32>> {
        let t = text.to_lowercase();
        let any = |words: &[&str]| -> f32 {
            if words.iter().any(|w| t.contains(w)) {
                1.0
            } else {
                0.0
            }
        };
        Ok(vec![
            any(&["red", "crimson", "scarlet"]),
            any(&["green", "grass", "forest"]),
            any(&["blue", "sky", "ocean", "sea", "water"]),
            any(&["bright", "white", "sunny", "light", "snow"]),
        ])
    }
}
