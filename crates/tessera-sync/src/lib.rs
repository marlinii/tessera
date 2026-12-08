//! The owner's phones sending their photos to the library (spec §5.3).
//!
//! A phone is another iroh node with a key of its own, like a hub — but not
//! a peer. It is paired once, with a one-time invite the library shows as a
//! QR code, and known by its key after that. It sees nothing of the
//! library; it only asks what the library lacks, and sends it.
//!
//! - **Asked, then sent.** The phone hashes each photo (BLAKE3, the
//!   library's own content hash) and asks "have you these?" a batch at a
//!   time; only what the library lacks travels. Photos the library had and
//!   the owner deleted are remembered, and not sent again.
//! - **Byte for byte.** The original file is what is kept — HEIC as HEIC —
//!   checked against its hash before the library takes it in. Previews are
//!   the hub's business.
//! - **Resumable.** A photo goes in chunks, each written before it is
//!   acknowledged; a phone that loses its connection, or is stopped by the
//!   system, starts again where the last acknowledged chunk ended.
//! - **The same roads.** The phone dials the hub's key like any peer does:
//!   directly at home (at the addresses its invite carried, or by mDNS), and
//!   away through the owner's relay, which the DHT names under the hub's
//!   key — the DHT never carries the hub's own address. No server of
//!   anyone's is asked anything.
//!
//! [`desk`] is the library's side; [`phone`] is the phone's.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod desk;
pub mod invite;
pub mod phone;
pub mod wire;

pub use desk::{Desk, Intake, Taken};
pub use invite::PhoneInvite;
pub use phone::{Have, HubLink, PhoneLink};
pub use tessera_relay::Network;

/// The protocol's ALPN. Bumped when a request changes shape.
pub const ALPN: &[u8] = b"tessera/phone/1";

/// The size a phone sends a photo in.
pub const CHUNK: u64 = 2 * 1024 * 1024;

/// The most a phone may send in one chunk.
pub const MAX_CHUNK: u64 = 8 * 1024 * 1024;

/// The largest file the library takes from a phone. It is put together in
/// memory to be checked against its hash.
pub const MAX_FILE: u64 = 512 * 1024 * 1024;

/// The most hashes asked about at once.
pub const MAX_ASK: usize = 1000;

/// What went wrong between a phone and its library.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// The other side answered, and the answer was no.
    #[error("{0}")]
    Refused(String),
    /// It could not be reached, or the connection failed.
    #[error("could not reach it: {0}")]
    Transport(String),
    /// Something arrived that is not what the protocol says.
    #[error("invalid: {0}")]
    Invalid(String),
    /// A file could not be read or written.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The library's own storage failed.
    #[error(transparent)]
    Core(#[from] tessera_core::Error),
}

impl SyncError {
    pub(crate) fn transport(e: impl std::fmt::Display) -> Self {
        SyncError::Transport(e.to_string())
    }
}

impl From<tessera_relay::RelayError> for SyncError {
    fn from(e: tessera_relay::RelayError) -> Self {
        match e {
            tessera_relay::RelayError::Refused(m) => SyncError::Refused(m),
            tessera_relay::RelayError::Invalid(m) => SyncError::Invalid(m),
            tessera_relay::RelayError::Io(e) => SyncError::Io(e),
            other => SyncError::Transport(other.to_string()),
        }
    }
}

/// What the library answers a phone it does not know.
pub const NOT_PAIRED: &str = "this phone is not paired with the library";

/// BLAKE3 of everything `reader` holds, and how much that was: the
/// library's content hash, computed the same way on the phone.
pub fn hash_reader(
    mut reader: impl std::io::Read,
) -> std::io::Result<(tessera_core::ContentHash, u64)> {
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((
        tessera_core::ContentHash::from_bytes(*hasher.finalize().as_bytes()),
        total,
    ))
}
