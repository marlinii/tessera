//! # tessera-ai
//!
//! Tessera's AI enrichment layer — the **Pro tier**. It turns images and text into
//! embeddings and answers semantic queries. All AI/ML dependencies live here, so
//! `tessera-core` / `tessera-index` / `tessera-store` stay zero-AI: that boundary
//! is the free/paid licensing seam (master spec §4).
//!
//! The [`Embedder`] trait is the provider seam (spec §12): a real CLIP-class model
//! is the production implementation, while [`MockEmbedder`] is a deterministic,
//! weight-free stand-in that lets the whole embed → store → search pipeline be
//! tested without model downloads.
#![forbid(unsafe_code)]

pub mod embedder;
pub mod semantic;

#[cfg(feature = "clip")]
pub mod clip;

pub use embedder::{Embedder, MockEmbedder};
pub use semantic::SemanticIndex;

#[cfg(feature = "clip")]
pub use clip::ClipEmbedder;
