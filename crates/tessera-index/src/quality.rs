//! Measuring a frame: focus, exposure, resolution (spec §6 Pass 1).
//!
//! These are the primitives, and they live in the free core for two reasons.
//! A standalone indexer with no models loaded should still be able to tell a
//! crisp frame from a blurred one — that is what makes "keep the best of this
//! burst" work without paying for anything. And the Pro appearance pass
//! (§6 Pass 2) needs exactly these numbers to build its aesthetic judgement
//! on, so having one implementation means the free tier and the paid tier can
//! never disagree about whether a photo is sharp.
//!
//! Measured at ingest, where the image is already decoded for its perceptual
//! hash and thumbnail — so this costs one more pass over pixels, not another
//! decode.

use image::imageops::FilterType;
use image::DynamicImage;
use tessera_core::Quality;

/// Longest side of the working copy used for focus measurement. Fixed, so a
/// 48-megapixel phone frame and a 2-megapixel one are judged on the same
/// amount of detail rather than the larger one winning for being larger.
const DETAIL_SIDE: u32 = 512;

/// Pixel count treated as "plenty". Above this, resolution stops counting for
/// anything; below it, a frame is progressively less worth enlarging.
const AMPLE_PIXELS: f32 = 2_000_000.0;

/// Measure a decoded image.
pub fn measure(image: &DynamicImage) -> Quality {
    let luma = luma_stats(image);
    Quality::new(
        sharpness(image),
        exposure(luma.mean, luma.clipped),
        resolution(image.width(), image.height()),
    )
}

/// Focus measure in `0.0..=1.0`: the variance of a Laplacian over a grayscale
/// working copy, squashed into a score. Blur removes exactly the
/// high-frequency energy this responds to.
pub fn sharpness(image: &DynamicImage) -> f32 {
    let work = if image.width().max(image.height()) > DETAIL_SIDE {
        image.resize(DETAIL_SIDE, DETAIL_SIDE, FilterType::Triangle)
    } else {
        image.clone()
    };
    let gray = work.to_luma8();
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    if w < 3 || h < 3 {
        return 0.0;
    }
    let px = gray.as_raw();
    let (mut sum, mut sum_sq, mut n) = (0.0f64, 0.0f64, 0u32);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let at = |dx: usize, dy: usize| px[(y + dy - 1) * w + (x + dx - 1)] as f64;
            let lap = 4.0 * at(1, 1) - at(0, 1) - at(2, 1) - at(1, 0) - at(1, 2);
            sum += lap;
            sum_sq += lap * lap;
            n += 1;
        }
    }
    if n == 0 {
        return 0.0;
    }
    let mean = sum / f64::from(n);
    let variance = (sum_sq / f64::from(n)) - mean * mean;
    // Saturating curve: ~0.5 at variance 300, approaching 1 for crisp detail.
    (variance / (variance + 300.0)).clamp(0.0, 1.0) as f32
}

/// Brightness statistics over the whole frame.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct LumaStats {
    /// Mean luminance in `0.0..=1.0`.
    pub mean: f32,
    /// Share of pixels crushed to black or blown to white.
    pub clipped: f32,
}

/// Sample the frame's brightness. Nearest-neighbor sampling keeps original
/// pixel values: an averaging resize would invent mid-tones and hide clipping.
pub fn luma_stats(image: &DynamicImage) -> LumaStats {
    const SIDE: u32 = 128;
    let work = image
        .resize_exact(SIDE, SIDE, FilterType::Nearest)
        .to_luma8();
    let total = (SIDE * SIDE) as f32;
    let mut sum = 0.0f64;
    let mut clipped = 0u32;
    for p in work.pixels() {
        let luma = f32::from(p[0]) / 255.0;
        sum += f64::from(luma);
        if !(0.02..=0.98).contains(&luma) {
            clipped += 1;
        }
    }
    LumaStats {
        mean: (sum / f64::from(total)) as f32,
        clipped: clipped as f32 / total,
    }
}

/// Exposure quality in `0.0..=1.0` from mean brightness and how much of the
/// frame is crushed or blown. A black frame and a white one both score 0.
pub fn exposure(mean: f32, clipped: f32) -> f32 {
    let balance = 1.0 - (2.0 * (mean - 0.5).abs()).min(1.0);
    let penalty = (clipped - 0.05).max(0.0) * 2.0;
    (balance - penalty).clamp(0.0, 1.0)
}

/// Resolution as a fraction of ample, floored so a small photo is penalized
/// but never discarded — a small frame of the right moment still beats a
/// large one of nothing.
pub fn resolution(width: u32, height: u32) -> f32 {
    ((width as f32 * height as f32) / AMPLE_PIXELS)
        .sqrt()
        .clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn noisy(w: u32, h: u32) -> DynamicImage {
        let mut img = RgbImage::new(w, h);
        let mut seed = 0x9e37_79b9u32;
        for (x, y, px) in img.enumerate_pixels_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (seed >> 16) as u8;
            *px = Rgb([(x as u8).wrapping_add(n), (y as u8).wrapping_add(n >> 1), n]);
        }
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn blur_costs_sharpness_and_the_score() {
        let sharp = noisy(600, 400);
        let blurred = DynamicImage::ImageRgb8(image::imageops::blur(&sharp.to_rgb8(), 4.0));
        let sharp = measure(&sharp);
        let blurred = measure(&blurred);
        assert!(
            sharp.sharpness > blurred.sharpness + 0.2,
            "{} vs {}",
            sharp.sharpness,
            blurred.sharpness
        );
        assert!(sharp.score > blurred.score);
    }

    #[test]
    fn a_black_frame_and_a_white_one_both_score_badly() {
        for shade in [0u8, 255] {
            let flat = DynamicImage::ImageRgb8(RgbImage::from_pixel(400, 300, Rgb([shade; 3])));
            let q = measure(&flat);
            assert_eq!(q.exposure, 0.0, "shade {shade}");
            assert!(q.score < 0.1);
        }
    }

    #[test]
    fn resolution_counts_but_cannot_sink_a_good_frame() {
        assert_eq!(resolution(2000, 1000), 1.0);
        assert!(resolution(640, 480) < 0.5);
        // The floor in the score means a small sharp frame still beats a large
        // blurred one — the moment matters more than the megapixels.
        let small_sharp = Quality::new(0.9, 0.9, resolution(640, 480));
        let big_blurred = Quality::new(0.1, 0.9, 1.0);
        assert!(small_sharp.score > big_blurred.score);
    }

    #[test]
    fn every_measurement_stays_in_range() {
        for image in [noisy(50, 50), noisy(4, 4)] {
            let q = measure(&image);
            for value in [q.sharpness, q.exposure, q.resolution, q.score] {
                assert!((0.0..=1.0).contains(&value), "out of range: {value}");
            }
        }
    }
}
