//! # tessera-index
//!
//! Ingestion for Tessera: recursive filesystem walk, BLAKE3 content hashing,
//! perceptual (dHash) hashing, EXIF extraction, and a resumable ingest pipeline
//! that drains the job queue. **Zero AI dependencies** — part of the free/open
//! standalone core (master spec §4, §5).
#![forbid(unsafe_code)]

pub mod decode;
pub mod edit;
pub mod exif;
pub mod geocode;
pub mod grouping;
pub mod hash;
pub mod ingest;
pub mod location;
pub mod overlay;
pub mod quality;
pub mod thumbnail;
pub mod walk;

pub use decode::DECODER_VERSION;
pub use edit::{CaptionPosition, CaptionSize, EditOp, EditWorkshop, Preview};
pub use geocode::ReverseGeocoder;
pub use ingest::{Indexer, Outcome, Progress, ScanStats};
pub use quality::{measure, LumaStats};
pub use thumbnail::ThumbnailCache;
