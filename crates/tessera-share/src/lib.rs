//! # tessera-share
//!
//! Hub-to-hub sharing (spec §9.2–§9.3, Phase 4): **iroh** is the pipe, the
//! owner's grants are what is allowed through it.
//!
//! - [`hub`] — a hub on the network: its key is its identity; it answers
//!   peers and asks them.
//! - [`invite`] — one-time pairing invites, carried out of band.
//! - [`policy`] — the owner's side of every request, decided against the
//!   store, transport-free and tested as such.
//! - [`wire`] — the requests and how they are framed.
//!
//! Zero AI dependencies: sharing is trust infrastructure, and lives in the
//! open core where it can be read.
#![forbid(unsafe_code)]

pub mod hub;
pub mod invite;
pub mod policy;
pub mod wire;

pub use hub::{load_or_create_key, Hub, HubConfig, Network, RemotePhoto, RemoteShare};
pub use policy::{Places, ShareLibrary};
pub use wire::Size;

/// What went wrong between two hubs.
#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    /// The other hub answered, and the answer was no. The words are theirs.
    #[error("refused: {0}")]
    Refused(String),
    /// The other hub could not be reached, or the connection failed.
    #[error("transport: {0}")]
    Transport(String),
    /// Something arrived that is not what the protocol says.
    #[error("invalid: {0}")]
    Invalid(String),
    /// This hub's own store failed.
    #[error(transparent)]
    Store(#[from] tessera_core::Error),
    /// A file could not be read or written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl ShareError {
    pub(crate) fn transport(e: impl std::fmt::Display) -> Self {
        ShareError::Transport(e.to_string())
    }
}
