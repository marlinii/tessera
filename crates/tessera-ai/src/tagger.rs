//! Real object tagging over the embedder Tessera already ships (spec §6
//! Pass 2 — "object & scene detection").
//!
//! The spec names a YOLO-class detector, and the [`ObjectDetector`] seam
//! still takes one. This is the provider that makes the pass *real today*:
//! a CLIP-class embedder can already put an image and a phrase in the same
//! space, so "is there a ladder in this photo" is a comparison against a
//! phrase rather than a model we don't have. It costs no extra weights — the
//! same embedder that powers semantic search does the work.
//!
//! What it is not: a detector. There are no boxes and no counts, and a photo
//! containing a truck cannot be distinguished from a photo *of* a truck. It
//! labels what a frame is about. A real detector slots into the same seam
//! later and re-tags the library by bumping its pass version.
//!
//! **Zero-shot ranking always has a winner**, which is the trap here: asked
//! to choose from a list, the model picks the closest label even for a photo
//! of nothing in particular. Two floors keep that in check — a label must win
//! a meaningful share of the probability mass *and* clear an absolute
//! similarity bar — because a library full of confidently wrong tags is worse
//! than one with fewer tags (precision over delight).

use std::path::Path;
use std::sync::Arc;

use image::DynamicImage;
use tessera_core::{Error, NewTag, Result};

use crate::embedder::Embedder;
use crate::objects::ObjectDetector;

/// The phrase each label is embedded as. CLIP-class models were trained on
/// captions, so a label reads better as a sentence than as a bare noun.
const PROMPT: &str = "a photo of";

/// Share of the probability mass a label must hold to be worth storing.
///
/// Calibrated against real photographs rather than guessed: at 6% a
/// still-water shot correctly tagged "lake" and "ocean" also picked up
/// "boat" — with no boat in it — and an illustrated landscape correctly
/// tagged "farmland" also picked up "desert". Both of those fall away here,
/// and nothing correct did.
const MIN_PROBABILITY: f32 = 0.10;

/// Absolute cosine floor. Softmax is relative — it will happily hand 90% to
/// the least-bad option — so a label also has to actually resemble the frame.
const MIN_SIMILARITY: f32 = 0.20;

/// CLIP's trained logit scale; the temperature its probabilities assume.
const LOGIT_SCALE: f32 = 100.0;

/// At most this many labels per photo.
const MAX_LABELS: usize = 5;

/// The default vocabulary: everyday subjects, plus the field-work terms the
/// launch vertical lives on (spec §17 — Pure-Link job-site photos).
///
/// Closed by design. An open-ended tagger invents vocabulary the owner never
/// searches for; this list is what a person would actually type.
pub const DEFAULT_VOCABULARY: &[&str] = &[
    // People and animals
    "a person",
    "a group of people",
    "a child",
    "a baby",
    "a crowd",
    "a dog",
    "a cat",
    "a horse",
    "a bird",
    "a cow",
    "a deer",
    "a fish",
    "an insect",
    "a rabbit",
    "a squirrel",
    "a small wild animal",
    // Utility and field work — the Pure-Link dogfood
    "a utility pole",
    "power lines",
    "an electrical transformer",
    "a bucket truck",
    "a ladder",
    "a cable spool",
    "a trench in the ground",
    "a manhole",
    "an electricity meter",
    "a telecom cabinet",
    "an antenna tower",
    "a hard hat",
    "a tool box",
    "a generator",
    "an excavator",
    "a traffic cone",
    "scaffolding",
    "a construction site",
    // Vehicles
    "a car",
    "a pickup truck",
    "a semi truck",
    "a van",
    "a bus",
    "a motorcycle",
    "a bicycle",
    "a boat",
    "an airplane",
    "a train",
    "a tractor",
    // Places and structures
    "a house",
    "an apartment building",
    "a skyscraper",
    "a barn",
    "a church",
    "a bridge",
    "a road",
    "a parking lot",
    "a fence",
    "a garden",
    "a swimming pool",
    "a playground",
    "a storefront",
    "a restaurant interior",
    "an office interior",
    "a kitchen",
    "a living room",
    "a bedroom",
    "a bathroom",
    "a garage",
    "a warehouse",
    "a staircase",
    // Landscape and weather
    "a mountain",
    "a forest",
    "a desert",
    "a beach",
    "the ocean",
    "a lake",
    "a river",
    "a waterfall",
    "a field of grass",
    "farmland",
    "snow",
    "fog",
    "a sunset",
    "a sunrise",
    "storm clouds",
    "clouds",
    "a clear blue sky",
    "a rainbow",
    "a city skyline",
    "a night sky",
    "a landscape",
    // Plants
    "a tree",
    "flowers",
    "a cactus",
    "a houseplant",
    "autumn leaves",
    // Objects and everyday things
    "food on a plate",
    "a birthday cake",
    "a cup of coffee",
    "a bottle",
    "a laptop",
    "a mobile phone",
    "a television",
    "a camera",
    "books",
    "furniture",
    "a clock",
    "a sign",
    "a whiteboard",
    "a document",
    "a receipt",
    "a map",
    "a painting",
    "a sculpture",
    "christmas decorations",
    "balloons",
    "luggage",
    "a backpack",
    "shoes",
    "a watch",
    "jewelry",
    "a guitar",
    "a piano",
    "sports equipment",
    "a ball",
    "a tent",
    "a campfire",
    "fireworks",
    "a wedding",
    "a graduation",
    "a concert stage",
    "a sports game",
    // Not every image in a photo library is a photograph.
    "an illustration",
    "a cartoon drawing",
    "a diagram",
];

/// Labels that mean someone was working, not visiting.
///
/// A library of these is a job log, and saying so is the difference between
/// "Jul 3 — O'Fallon" and "Work in O'Fallon". Drawn from the vocabulary's
/// utility and field-work block (spec §17: the launch vertical).
pub fn is_fieldwork(label: &str) -> bool {
    matches!(
        label,
        "utility pole"
            | "power lines"
            | "electrical transformer"
            | "bucket truck"
            | "ladder"
            | "cable spool"
            | "trench in the ground"
            | "manhole"
            | "electricity meter"
            | "telecom cabinet"
            | "antenna tower"
            | "hard hat"
            | "tool box"
            | "generator"
            | "excavator"
            | "traffic cone"
            | "scaffolding"
            | "construction site"
    )
}

/// One vocabulary entry: the word the owner searches for, and the phrase's
/// embedding.
struct Label {
    /// The stored tag (the prompt phrase, minus its article).
    name: String,
    /// L2-normalized embedding of the full prompt.
    vector: Vec<f32>,
}

/// Tags photos by comparing them against a fixed vocabulary in the embedder's
/// shared image/text space.
///
/// Generic over the embedder, so the same logic that runs on real CLIP is
/// exercised in tests with a deterministic stand-in.
pub struct EmbeddingTagger<E: ?Sized> {
    /// Who this tagger is, for the library's record of who did the work: the
    /// embedder's model id, because that is the thing whose output changes.
    /// A tagger over a stand-in embedder is a stand-in, and says so.
    provider: String,
    embedder: Arc<E>,
    labels: Vec<Label>,
    min_probability: f32,
    min_similarity: f32,
    max_labels: usize,
}

impl<E: Embedder + ?Sized> EmbeddingTagger<E> {
    /// Build a tagger over the default vocabulary, embedding every phrase now
    /// so the pass itself is one image embedding per photo.
    pub fn new(embedder: Arc<E>) -> Result<Self> {
        Self::with_vocabulary(embedder, DEFAULT_VOCABULARY)
    }

    /// Build a tagger over a custom vocabulary.
    pub fn with_vocabulary(embedder: Arc<E>, vocabulary: &[&str]) -> Result<Self> {
        if vocabulary.is_empty() {
            return Err(Error::InvalidData("a tagger needs a vocabulary".into()));
        }
        let mut labels = Vec::with_capacity(vocabulary.len());
        for phrase in vocabulary {
            let vector = normalize(embedder.embed_text(&format!("{PROMPT} {phrase}"))?);
            labels.push(Label {
                name: tag_name(phrase),
                vector,
            });
        }
        Ok(Self {
            provider: format!("tagger/{}", embedder.model_id()),
            embedder,
            labels,
            min_probability: MIN_PROBABILITY,
            min_similarity: MIN_SIMILARITY,
            max_labels: MAX_LABELS,
        })
    }

    /// Override the confidence floors (mostly for calibration experiments).
    pub fn with_thresholds(mut self, min_probability: f32, min_similarity: f32) -> Self {
        self.min_probability = min_probability;
        self.min_similarity = min_similarity;
        self
    }

    /// How many labels this tagger knows.
    pub fn vocabulary_size(&self) -> usize {
        self.labels.len()
    }

    /// Rank the whole vocabulary against an image: `(label, similarity,
    /// probability)`, best first. Exposed for calibration and demos.
    pub fn rank(&self, image: &DynamicImage) -> Result<Vec<(String, f32, f32)>> {
        let vector = normalize(self.embedder.embed_image(image)?);
        let similarities: Vec<f32> = self
            .labels
            .iter()
            .map(|l| dot(&vector, &l.vector))
            .collect();
        let probabilities = softmax(&similarities, LOGIT_SCALE);

        let mut ranked: Vec<(String, f32, f32)> = self
            .labels
            .iter()
            .zip(similarities.iter().zip(probabilities.iter()))
            .map(|(label, (&sim, &p))| (label.name.clone(), sim, p))
            .collect();
        ranked.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
        Ok(ranked)
    }
}

impl<E: Embedder + ?Sized> ObjectDetector for EmbeddingTagger<E> {
    fn provider(&self) -> &str {
        &self.provider
    }

    /// A different revision from the mock's, so switching a library onto real
    /// tagging re-tags it rather than leaving the placeholder labels in place.
    fn pass_version(&self) -> i64 {
        2
    }

    fn detect(&self, _path: &Path, image: &DynamicImage) -> Result<Vec<NewTag>> {
        let ranked = self.rank(image)?;
        Ok(ranked
            .into_iter()
            .filter(|(_, similarity, probability)| {
                *probability >= self.min_probability && *similarity >= self.min_similarity
            })
            .take(self.max_labels)
            .map(|(tag, _, probability)| NewTag {
                tag,
                confidence: probability,
            })
            .collect())
    }
}

/// The searchable word inside a prompt phrase: `"a utility pole"` → `"utility
/// pole"`. The article helps the model and hurts the owner.
pub(crate) fn tag_name(phrase: &str) -> String {
    let lower = phrase.trim().to_lowercase();
    for article in ["a ", "an ", "the "] {
        if let Some(rest) = lower.strip_prefix(article) {
            return rest.to_string();
        }
    }
    lower
}

fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > f32::EPSILON {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Softmax at CLIP's logit scale, computed against the maximum for stability.
fn softmax(values: &[f32], scale: f32) -> Vec<f32> {
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = values.iter().map(|v| ((v - max) * scale).exp()).collect();
    let total: f32 = exps.iter().sum();
    if total <= f32::EPSILON {
        return vec![0.0; values.len()];
    }
    exps.into_iter().map(|e| e / total).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedder::MockEmbedder;
    use image::{Rgb, RgbImage};

    fn solid(rgb: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 32, Rgb(rgb)))
    }

    /// The mock embedder understands colour words, so a colour vocabulary
    /// exercises the ranking, the floors, and the naming without weights.
    fn tagger(vocabulary: &[&str]) -> EmbeddingTagger<MockEmbedder> {
        EmbeddingTagger::with_vocabulary(Arc::new(MockEmbedder::new()), vocabulary).unwrap()
    }

    #[test]
    fn labels_drop_their_articles_but_keep_the_words() {
        assert_eq!(tag_name("a utility pole"), "utility pole");
        assert_eq!(tag_name("an airplane"), "airplane");
        assert_eq!(tag_name("the ocean"), "ocean");
        assert_eq!(tag_name("power lines"), "power lines");
        assert_eq!(tag_name("  A Bucket Truck "), "bucket truck");
    }

    #[test]
    fn the_default_vocabulary_is_clean() {
        let names: Vec<String> = DEFAULT_VOCABULARY.iter().map(|p| tag_name(p)).collect();
        let unique: std::collections::HashSet<&String> = names.iter().collect();
        assert_eq!(
            unique.len(),
            names.len(),
            "duplicate labels in the vocabulary"
        );
        assert!(names
            .iter()
            .all(|n| n == &n.to_lowercase() && !n.is_empty()));
        // The launch vertical's words are in there.
        for expected in ["utility pole", "ladder", "bucket truck", "power lines"] {
            assert!(names.iter().any(|n| n == expected), "missing {expected}");
        }
    }

    #[test]
    fn the_winning_label_is_the_one_the_image_looks_like() {
        let tagger = tagger(&["red", "green", "blue"]);
        let tags = tagger
            .detect(Path::new("/x.jpg"), &solid([230, 20, 20]))
            .unwrap();
        assert_eq!(tags.first().map(|t| t.tag.as_str()), Some("red"));

        let tags = tagger
            .detect(Path::new("/x.jpg"), &solid([20, 20, 230]))
            .unwrap();
        assert_eq!(tags.first().map(|t| t.tag.as_str()), Some("blue"));
    }

    #[test]
    fn confidence_is_a_share_of_the_mass_not_a_raw_score() {
        let tagger = tagger(&["red", "green", "blue"]);
        let tags = tagger
            .detect(Path::new("/x.jpg"), &solid([230, 20, 20]))
            .unwrap();
        let total: f32 = tags.iter().map(|t| t.confidence).sum();
        assert!(total <= 1.0 + 1e-3, "probabilities summed to {total}");
        assert!(tags[0].confidence > 0.0 && tags[0].confidence <= 1.0);
    }

    #[test]
    fn nothing_is_tagged_when_nothing_resembles_the_vocabulary() {
        // The absolute floor is what stops zero-shot ranking from always
        // producing a winner: a frame unlike every phrase gets no tags.
        let tagger = tagger(&["red", "green", "blue"]).with_thresholds(0.0, 0.99);
        assert!(tagger
            .detect(Path::new("/x.jpg"), &solid([128, 128, 128]))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_tagger_reports_a_different_pass_than_the_mock_detector() {
        // So switching a library onto real tagging re-tags it instead of
        // leaving the placeholder labels behind.
        let tagger = tagger(&["red"]);
        assert_ne!(
            tagger.pass_version(),
            crate::objects::MockObjectDetector::new().pass_version()
        );
    }

    #[test]
    fn an_empty_vocabulary_is_refused() {
        assert!(EmbeddingTagger::with_vocabulary(Arc::new(MockEmbedder::new()), &[]).is_err());
    }
}
