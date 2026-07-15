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

pub mod caption;
pub mod embedder;
pub mod rollup;
pub mod semantic;

#[cfg(feature = "clip")]
pub mod clip;

#[cfg(feature = "moondream")]
pub mod moondream;

pub use caption::{CaptionIndex, Captioner, MockCaptioner};
pub use embedder::{Embedder, MockEmbedder};
pub use rollup::{BrainReport, RollupEngine};
pub use semantic::SemanticIndex;

#[cfg(feature = "clip")]
pub use clip::ClipEmbedder;

#[cfg(feature = "moondream")]
pub use moondream::MoondreamCaptioner;
