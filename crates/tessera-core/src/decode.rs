//! Files the library holds but could not read (spec §5.1).
//!
//! A photo library on a real machine contains formats the decoder does not
//! know — a phone's HEIC, a camera's RAW, something half-copied. Three things
//! have to be true about those, and this is where they are recorded:
//!
//! 1. **They are still in the library.** The owner has the file; pretending
//!    otherwise would be a lie about what they have.
//! 2. **They are not retried forever.** Without a record, every pass re-opens
//!    and re-fails on every cycle, for the life of the daemon.
//! 3. **They come back when the decoder improves.** The record carries the
//!    decoder version that failed, so adding a format makes every previously
//!    unreadable file eligible again — no re-import, nothing for the owner to
//!    do.

use serde::Serialize;

use crate::error::Result;
use crate::model::{PhotoId, Timestamp};

/// A file in the library whose pixels could not be read.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct DecodeFailure {
    /// The photo whose file could not be decoded.
    pub photo_id: PhotoId,
    /// Which decoder build gave up on it.
    pub decoder_version: i64,
    /// What went wrong, in words the owner can act on.
    pub reason: String,
    /// When it was last attempted.
    pub failed_at: Timestamp,
}

/// Storage for unreadable files.
pub trait DecodeStore {
    /// Record that a photo's file could not be decoded by this build.
    fn record_decode_failure(
        &self,
        photo: PhotoId,
        decoder_version: i64,
        reason: &str,
    ) -> Result<()>;

    /// Forget failures from older decoder builds, so files they could not read
    /// are tried again. Returns how many were cleared.
    fn clear_stale_decode_failures(&self, decoder_version: i64) -> Result<u64>;

    /// How many files in the library could not be read.
    fn unreadable_count(&self) -> Result<u64>;

    /// The unreadable files, newest first — the owner's answer to "what did it
    /// skip, and why".
    fn unreadable(&self, limit: usize) -> Result<Vec<DecodeFailure>>;

    /// The decoder build this library's pixel-derived facts were made with.
    fn processed_decoder_version(&self) -> Result<i64>;

    /// Throw away every fact derived from pixels — embeddings, text,
    /// appearance, tags, faces, captions — and record the decoder build that
    /// will redo them.
    ///
    /// This is what a decoder change costs. When the library starts seeing an
    /// image differently — a format it could not read before, or a photo it
    /// was reading sideways — everything downstream was computed from the
    /// wrong pixels. Re-running is the only honest answer; the alternative is
    /// a library that is quietly half-right forever. Originals are untouched
    /// and nothing is re-imported.
    fn reprocess_for_decoder(&self, decoder_version: i64) -> Result<()>;
}
