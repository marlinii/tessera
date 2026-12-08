//! Who did the work (spec §5.1, §6).
//!
//! Every derived pass is incremental: a photo carries a marker saying it has
//! been read, or looked at, or scanned, and the pass skips it forever after.
//! That marker is only honest if it also says *what* produced it. A library
//! whose text was "read" by a stand-in, and which is then run by a real
//! recogniser, must not sit there with its markers claiming the work is done —
//! it would be permanently, silently empty, and nothing in it would say why.
//!
//! Two passes already get this right by construction: embeddings and captions
//! are stored per model, so pointing the library at a different model makes
//! every photo pending again. The others were keyed on a version number
//! compiled into the pass, which is a promise each new provider has to
//! remember to keep — and one of them did not: the real OCR reader shipped
//! with the same pass version as the stand-in, so a library "read" by the
//! stand-in would never be read again.
//!
//! This is the same fact the decode seam records about decoders
//! ([`crate::decode::DecodeStore::reprocess_for_decoder`]), at pass
//! granularity: when the thing doing the work changes, the work is redone.
//! Originals are untouched and nothing is re-imported — only facts derived by
//! a tool that is no longer the tool.

use crate::Result;

/// A pass whose facts depend on which tool produced them.
///
/// Embeddings and captions are absent on purpose: they are already stored per
/// model, which is this same idea expressed in the schema.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Pass {
    /// Reading text off the pixels.
    Text,
    /// Naming what is in the frame.
    Objects,
    /// Colour, quality, and what kind of image this is.
    Appearance,
    /// Finding faces (on by default, local-only — Design Law 7).
    Faces,
}

impl Pass {
    /// Every pass, for the caller that has to do something to all of them.
    pub const ALL: [Pass; 4] = [Pass::Text, Pass::Objects, Pass::Appearance, Pass::Faces];

    /// The stable key this pass is recorded under.
    pub fn as_str(self) -> &'static str {
        match self {
            Pass::Text => "text",
            Pass::Objects => "objects",
            Pass::Appearance => "appearance",
            Pass::Faces => "faces",
        }
    }
}

/// Which tool produced each pass's facts, and what to do when it changes.
pub trait ProviderStore {
    /// The provider recorded as having done `pass`, if one is.
    ///
    /// `None` means nobody has claimed it: either the library is new, or it
    /// was processed by a build that did not record this.
    fn pass_provider(&self, pass: Pass) -> Result<Option<String>>;

    /// Declare the provider now doing `pass`, and discard the pass's facts if
    /// something else produced them. Returns how many photos became pending.
    ///
    /// An unrecorded provider counts as a different one. A library carrying
    /// facts of unknown origin is exactly the case this exists for, and the
    /// alternative — assuming they are fine — is the bug: results produced by
    /// a stand-in would be kept forever on the strength of having no idea
    /// where they came from. Redoing them costs one pass and can only make
    /// the library more true.
    fn adopt_provider(&self, pass: Pass, provider: &str) -> Result<u64>;
}
