//! # tessera-store
//!
//! SQLite-backed implementation of the `tessera-core` storage traits: schema,
//! migrations, and a typed query API. **Zero AI dependencies** — together with
//! `tessera-core` this is the free/open standalone core (master spec §4).
#![forbid(unsafe_code)]

mod appearance;
mod brain;
mod captions;
mod carry;
mod decode;
mod edit;
mod faces;
mod insight;
mod jobs;
mod migrations;
mod ocr;
mod policy;
mod provider;
mod rescue;
mod seal;
mod share;
mod sources;
mod sqlite;
mod suggest;
mod tags;
mod vault;
mod vectors;

pub use seal::FaceKey;
pub use sqlite::SqliteStore;
