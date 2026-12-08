//! # tessera-store
//!
//! SQLite-backed implementation of the `tessera-core` storage traits: schema,
//! migrations, and a typed query API. **Zero AI dependencies** — together with
//! `tessera-core` this is the free/open standalone core (master spec §4).
#![forbid(unsafe_code)]

mod ai_brains;
mod appearance;
mod brain;
mod captions;
mod carry;
mod decode;
mod edit;
mod faces;
mod insight;
mod jobs;
pub mod keychain;
pub mod library;
pub mod library_key;
mod migrations;
mod ocr;
mod phones;
mod policy;
mod provider;
mod receipts;
mod rescue;
mod seal;
mod share;
mod sources;
mod sqlite;
mod suggest;
mod tags;
mod vault;
mod vectors;

pub use library::{open_library, unlock_library, Opened};
pub use library_key::LibrarySecret;
pub use seal::FaceKey;
pub use sqlite::SqliteStore;
