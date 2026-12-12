//! # tessera-export
//!
//! Two things the library can put its name to (master spec §13.2, §14.1):
//!
//! - **Receipts**: for every original, the hub's signed word that a file
//!   with this content was taken in at this time ([`sign`]).
//! - **Exports**: what the library knows, written out as datasets the
//!   owner can train on or load elsewhere, under a signed manifest
//!   ([`export`](mod@export)).
//!
//! Both are the owner's, on the owner's machine. Nothing here opens a
//! socket: an export is a folder beside the library until the owner moves
//! it. **Zero AI dependencies.**
#![forbid(unsafe_code)]

pub mod export;
pub mod provenance;
pub mod sign;

pub use export::{
    export, list, verify, FileEntry, Kind, Manifest, Options, Report, Source, Usage, Verified,
};
pub use sign::{merkle_root, verify_receipt, Signer};
