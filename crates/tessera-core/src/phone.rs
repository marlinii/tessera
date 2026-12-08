//! The owner's phones (spec §5.3): devices of their own that send the photos
//! they take to the library.
//!
//! A phone is not a peer. A peer is someone else's hub, seeing only what is
//! shared with it; a phone is the owner's, and sees nothing — it only gives.
//! It is paired once, by a one-time invite the library shows as a QR code,
//! and known after that by its key alone: the transport authenticates the
//! key before a byte is read, so a phone's word for who it is is never
//! taken.

use serde::{Deserialize, Serialize};

use crate::{ContentHash, Result, Timestamp};

/// A paired phone's row id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct PhoneId(pub i64);

/// A phone paired with this library.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Phone {
    /// Its row id.
    pub id: PhoneId,
    /// Its key: who it is, to the transport.
    pub endpoint: String,
    /// What the owner calls it ("Pixel 9"), as it last said.
    pub name: String,
    /// The maker and model it reports, for telling two apart.
    pub model: String,
    /// The folder, under the library's `phones/`, its photos are kept in:
    /// chosen at pairing, never moved, so a renamed phone's photos stay
    /// where they are.
    pub folder: String,
    /// When it was paired.
    pub paired_at: Timestamp,
    /// When it last connected.
    pub last_seen: Option<Timestamp>,
    /// Photos it has sent.
    pub photos: i64,
    /// Their size, in bytes.
    pub bytes: i64,
}

/// Where the library keeps its phones.
pub trait PhoneStore {
    /// Pair `endpoint` as a phone called `name`, with photos kept in
    /// `folder`; a phone paired before keeps its folder and counts, and takes
    /// the new name.
    fn pair_phone(&self, endpoint: &str, name: &str, model: &str, folder: &str) -> Result<Phone>;

    /// The phone with this key, if it is paired.
    fn phone_by_endpoint(&self, endpoint: &str) -> Result<Option<Phone>>;

    /// One phone.
    fn get_phone(&self, id: PhoneId) -> Result<Option<Phone>>;

    /// Every paired phone, most recently seen first.
    fn phones(&self) -> Result<Vec<Phone>>;

    /// Unpair a phone. Its photos stay in the library; it can send no more
    /// until it is paired again. `false` if there was no such phone.
    fn unpair_phone(&self, id: PhoneId) -> Result<bool>;

    /// It connected, now, calling itself `name`.
    fn phone_seen(&self, id: PhoneId, name: &str, model: &str) -> Result<()>;

    /// It sent `hash`, of `bytes` bytes. Remembered even after the photo is
    /// deleted from the library, so a phone does not send it again.
    fn phone_sent(&self, id: PhoneId, hash: &ContentHash, bytes: u64) -> Result<()>;

    /// For each hash, whether the library already has it — as a photo, or
    /// as one a phone sent before, deleted since.
    fn has_content(&self, hashes: &[ContentHash]) -> Result<Vec<bool>>;
}
