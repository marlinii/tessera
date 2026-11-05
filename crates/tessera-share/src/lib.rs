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
//! - [`relay`] — sharing while one side is offline: what the owner leaves
//!   on a relay, and how a peer collects it.
//! - [`seal`] — encryption for what waits on a relay: boxes sealed to a
//!   hub, and per-collection keys.
//! - [`wire`] — the requests and how they are framed.
//!
//! Zero AI dependencies: sharing is trust infrastructure, and lives in the
//! open core where it can be read.
#![forbid(unsafe_code)]

pub mod code;
pub mod hub;
pub mod invite;
pub mod policy;
pub mod relay;
pub mod seal;
pub mod wire;

pub use hub::{
    key_from_hex, key_to_hex, load_or_create_key, new_key, Answer, Hub, HubConfig, Member, Network,
    RemotePhoto, RemoteShare,
};
pub use iroh::SecretKey;
pub use policy::{grant, Grant, Places, ShareLibrary};
pub use relay::{Kept, Manifest, Mirror, PublishReport, SyncReport};
pub use tessera_relay::{Relay, RelayConfig};
pub use wire::{Question, Size};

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

impl From<tessera_relay::RelayError> for ShareError {
    fn from(e: tessera_relay::RelayError) -> Self {
        use tessera_relay::RelayError as R;
        match e {
            R::Refused(m) => ShareError::Refused(m),
            R::Transport(m) => ShareError::Transport(m),
            R::Invalid(m) => ShareError::Invalid(m),
            R::Storage(e) => ShareError::Invalid(e.to_string()),
            R::Io(e) => ShareError::Io(e),
        }
    }
}

impl ShareError {
    pub(crate) fn transport(e: impl std::fmt::Display) -> Self {
        ShareError::Transport(e.to_string())
    }
}
