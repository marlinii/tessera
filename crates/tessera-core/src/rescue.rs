//! Rescued from screenshots (spec §10.4): the photographs that live only
//! inside screenshots — a picture sent in a chat, a frame of a video call,
//! a post in a feed — found by the appearance pass, offered to the owner,
//! and, when they say so, cut out and kept as photos of their own.
//!
//! Everything here is the owner's own: where in a screenshot its photo is,
//! which the owner rescued and which they said were not photos. Nothing of
//! it is shared; a rescued photo is a photo like any other from then on.

use serde::Serialize;

use crate::error::Result;
use crate::model::{PhotoId, Timestamp};

/// A screenshot holding a photograph the owner has not yet rescued or
/// turned down.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Rescuable {
    /// The screenshot.
    pub screenshot: PhotoId,
    /// Where its photograph is: `[x, y, w, h]` as fractions of the frame.
    pub within: [f32; 4],
    /// When the screenshot was taken — when the owner saw the photo.
    pub taken_at: Option<Timestamp>,
}

/// What the owner made of a screenshot's photograph.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "photo")]
pub enum Rescue {
    /// Cut out and kept, as this photo.
    Rescued(PhotoId),
    /// Not a photograph, the owner said.
    Dismissed,
}

/// Storage for rescues.
pub trait RescueStore {
    /// Note where a screenshot's photograph is. Its appearance being
    /// analysed again forgets it, so a screenshot no longer judged to hold
    /// one stops being offered.
    fn put_photo_within(&self, screenshot: PhotoId, within: [f32; 4]) -> Result<()>;

    /// Where a screenshot's photograph is, if it holds one.
    fn photo_within(&self, screenshot: PhotoId) -> Result<Option<[f32; 4]>>;

    /// Screenshots holding a photograph, not yet rescued or turned down,
    /// newest first: active, outside every vault.
    fn rescuable(&self, limit: usize) -> Result<Vec<Rescuable>>;

    /// How many there are.
    fn count_rescuable(&self) -> Result<u64>;

    /// What the owner made of a screenshot's photograph, if anything.
    fn rescue_of(&self, screenshot: PhotoId) -> Result<Option<Rescue>>;

    /// Record what the owner made of it.
    fn record_rescue(&self, screenshot: PhotoId, rescue: Rescue) -> Result<()>;

    /// Forget it — undo — so the screenshot is offered again. `false` if
    /// there was nothing to forget.
    fn forget_rescue(&self, screenshot: PhotoId) -> Result<bool>;

    /// The screenshot a photo was rescued from, if it was.
    fn rescued_from(&self, photo: PhotoId) -> Result<Option<PhotoId>>;
}
