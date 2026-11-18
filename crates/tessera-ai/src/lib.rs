//! # tessera-ai
//!
//! Tessera's AI enrichment layer — the **Pro tier**. It turns images and text into
//! embeddings and answers semantic queries. All AI/ML dependencies live here, so
//! `tessera-core` / `tessera-index` / `tessera-store` stay zero-AI: that boundary
//! is the free/paid licensing seam (master spec §4).
//!
//! The [`Embedder`] and [`Captioner`] traits are the provider seams (spec §12):
//! real CLIP-class / VLM models are the production implementations, while
//! [`MockEmbedder`] / [`MockCaptioner`] are deterministic, weight-free stand-ins
//! that let the whole enrich → store → search pipeline be tested without model
//! downloads.
#![forbid(unsafe_code)]

pub mod appearance;
pub mod apps;
pub mod assets;
pub mod caption;
pub mod embedder;
pub mod face;
#[cfg(any(
    feature = "clip",
    feature = "moondream",
    feature = "ocr",
    feature = "faces",
    feature = "studio"
))]
pub mod fingerprint;
pub mod objects;
pub mod ocr;
pub mod providers;
pub mod rescue;
pub mod rollup;
pub mod semantic;
pub mod service;
pub mod story;
pub mod studio;
pub mod tagger;
pub mod words;

#[cfg(feature = "clip")]
pub mod clip;

#[cfg(feature = "studio")]
pub mod diffusion;

#[cfg(feature = "moondream")]
pub mod moondream;

#[cfg(feature = "ocr")]
pub mod ocrs_reader;

#[cfg(feature = "faces")]
pub mod yunet_sface;

#[cfg(any(feature = "faces", test))]
mod onnx_patch;

pub use appearance::{
    AppearanceAnalyzer, AppearanceIndex, AppearanceReport, PhotoSignals, PixelAnalyzer,
};
pub use assets::{identifiers, AssetId};
pub use caption::{CaptionIndex, Captioner, MockCaptioner};
pub use embedder::{Embedder, MockEmbedder};
pub use face::{FaceDetector, FaceIndex, FaceReport, MockFaceDetector};
pub use objects::{MockObjectDetector, ObjectDetector, ObjectIndex, ObjectReport};
pub use ocr::{MockOcrReader, OcrIndex, OcrReader, OcrReport};
pub use rollup::{BrainReport, RollupEngine};
pub use semantic::{EmbedReport, SemanticIndex};
pub use service::{Service, ServiceCaptioner, ServiceReader, ServiceTagger};
pub use studio::{Made, PixelStudio, Studio, StudioOp, Style, STUDIO_OPS};
pub use tagger::{EmbeddingTagger, DEFAULT_VOCABULARY};
pub use words::{MockTextEmbedder, ServiceTextEmbedder, TextEmbedder, WordsIndex};

#[cfg(feature = "clip")]
pub use clip::ClipEmbedder;

#[cfg(feature = "studio")]
pub use diffusion::DiffusionStudio;

#[cfg(feature = "moondream")]
pub use moondream::MoondreamCaptioner;

#[cfg(feature = "ocr")]
pub use ocrs_reader::OcrsReader;

#[cfg(feature = "faces")]
pub use yunet_sface::YunetSfaceDetector;

/// Whether a provider or model name belongs to a stand-in rather than a real
/// model.
///
/// The stand-ins exist so the whole pipeline — read, store, index, search,
/// tier — can be verified without downloading weights, and every one of them
/// names itself `mock-…`. That convention is load-bearing in three places:
/// the library refuses to let a stand-in's caption describe someone's life,
/// the interface refuses to present its output as an observation, and the
/// daemon says out loud which passes have no real model behind them. Keeping
/// the rule in one function is what stops those three from drifting apart.
///
/// Composite providers are split first, so a tagger built on a stand-in
/// embedder (`tagger/mock-color-v1`) is itself a stand-in.
pub fn is_stand_in(provider: &str) -> bool {
    provider
        .split(['/', '+'])
        .any(|part| part.starts_with("mock"))
}

#[cfg(test)]
mod stand_in_tests {
    use super::*;

    #[test]
    fn a_stand_in_is_recognised_however_it_is_wrapped() {
        assert!(is_stand_in("mock-ocr"));
        assert!(is_stand_in("mock-caption-v1"));
        // A real tagger over a stand-in embedder produces stand-in tags.
        assert!(is_stand_in("tagger/mock-color-v1"));

        assert!(!is_stand_in("ocrs"));
        assert!(!is_stand_in("pixel"));
        assert!(!is_stand_in("tagger/openai/clip-vit-base-patch32"));
    }
}
