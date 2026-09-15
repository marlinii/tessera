//! Quality scoring (spec §6 Pass 1): is this frame sharp, well exposed, and
//! big enough to be worth keeping?
//!
//! Part of the **free** core, on purpose. Choosing the best frame of a burst
//! is not an AI question — it is arithmetic over pixels, and a standalone
//! indexer with no models loaded should still be able to tell a crisp shot
//! from a blurred one. The Pro appearance pass (§6 Pass 2) builds a richer
//! aesthetic judgement on top of the same measurements; this is the floor
//! everyone gets.

use serde::{Deserialize, Serialize};

/// What a photo's pixels say about its technical quality. Every field is
/// `0.0..=1.0`, so they stay comparable across a library of mixed cameras.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Quality {
    /// Focus and detail: high-frequency energy in the frame.
    pub sharpness: f32,
    /// Exposure: both crushed blacks and blown highlights score low.
    pub exposure: f32,
    /// Resolution, as a fraction of "plenty" — a 2 megapixel frame is 1.0.
    pub resolution: f32,
    /// One number combining the three, for ranking frames against each other.
    pub score: f32,
}

impl Quality {
    /// Combine measurements into the ranking score.
    ///
    /// Sharpness dominates because it is the one a person notices first and
    /// the one that cannot be fixed later; resolution only pulls a frame down
    /// when it is genuinely small.
    pub fn new(sharpness: f32, exposure: f32, resolution: f32) -> Self {
        let score = (0.6 * sharpness + 0.4 * exposure) * resolution.clamp(0.5, 1.0);
        Self {
            sharpness,
            exposure,
            resolution,
            score: score.clamp(0.0, 1.0),
        }
    }
}
