//! Content hashing (BLAKE3) and perceptual hashing (dHash).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use image::DynamicImage;
use tessera_core::{ContentHash, Phash, Result};

/// Stream a file through BLAKE3 and return its content hash (the exact-dedup identity).
///
/// A file the library keeps sealed is hashed as what it holds, so a photo
/// is the same photo sealed or not.
pub fn content_hash_file(path: &Path) -> Result<ContentHash> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut head = 0;
    while head < 4 {
        let n = file.read(&mut buf[head..4])?;
        if n == 0 {
            break;
        }
        head += n;
    }
    if tessera_core::sealed::is_sealed(&buf[..head]) {
        return Ok(content_hash_bytes(&tessera_core::sealed::read(path)?));
    }
    hasher.update(&buf[..head]);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(ContentHash::from_bytes(*hasher.finalize().as_bytes()))
}

/// Content-hash bytes already held in memory.
pub fn content_hash_bytes(bytes: &[u8]) -> ContentHash {
    ContentHash::from_bytes(*blake3::hash(bytes).as_bytes())
}

/// A 64-bit dHash: reduce to 9×8 grayscale, then set one bit per row-adjacent pair
/// where the left pixel is brighter than its right neighbor. Robust to scaling and
/// mild edits, so visually similar images have a small Hamming distance.
pub fn perceptual_hash(img: &DynamicImage) -> Phash {
    let small =
        image::imageops::resize(&img.to_luma8(), 9, 8, image::imageops::FilterType::Triangle);
    let mut bits: u64 = 0;
    let mut idx = 0u32;
    for y in 0..8u32 {
        for x in 0..8u32 {
            let left = small.get_pixel(x, y).0[0];
            let right = small.get_pixel(x + 1, y).0[0];
            if left > right {
                bits |= 1u64 << idx;
            }
            idx += 1;
        }
    }
    Phash(bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    /// Left half white, right half black — a strong vertical edge (nonzero dHash).
    fn vertical_split() -> DynamicImage {
        let mut img = RgbImage::new(32, 32);
        for (x, _y, px) in img.enumerate_pixels_mut() {
            let v = if x < 16 { 255 } else { 0 };
            *px = Rgb([v, v, v]);
        }
        DynamicImage::ImageRgb8(img)
    }

    /// Top half white, bottom half black — no horizontal change, so a different dHash.
    fn horizontal_split() -> DynamicImage {
        let mut img = RgbImage::new(32, 32);
        for (_x, y, px) in img.enumerate_pixels_mut() {
            let v = if y < 16 { 255 } else { 0 };
            *px = Rgb([v, v, v]);
        }
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn content_hash_is_deterministic_and_distinct() {
        assert_eq!(content_hash_bytes(b"hello"), content_hash_bytes(b"hello"));
        assert_ne!(content_hash_bytes(b"hello"), content_hash_bytes(b"world"));
    }

    #[test]
    fn perceptual_hash_tracks_visual_similarity() {
        let a = perceptual_hash(&vertical_split());
        let b = perceptual_hash(&vertical_split()); // identical content
        let c = perceptual_hash(&horizontal_split()); // different structure

        assert_eq!(
            a.hamming_distance(b),
            0,
            "identical images hash identically"
        );
        assert_ne!(a.0, 0, "a vertical edge must set some bits");
        assert!(
            a.hamming_distance(c) >= 4,
            "distinct structure should be far apart; got {}",
            a.hamming_distance(c)
        );
    }
}
