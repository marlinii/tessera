//! On-disk thumbnail cache: small JPEG previews keyed by content hash.
//!
//! Thumbnails are sharded by the first two hex characters of the hash
//! (`root/ab/abcd….jpg`) to keep directories small, and keyed by content hash so
//! byte-identical files (across paths) share one thumbnail.

use std::path::{Path, PathBuf};

use image::DynamicImage;
use tessera_core::{ContentHash, Error, Result};

/// Default longest-edge size for generated thumbnails.
pub const DEFAULT_MAX_EDGE: u32 = 384;

/// A content-addressed thumbnail cache on the filesystem.
#[derive(Clone, Debug)]
pub struct ThumbnailCache {
    root: PathBuf,
    max_edge: u32,
}

/// Distinguishes one in-flight thumbnail write from another.
static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl ThumbnailCache {
    /// Create a cache rooted at `root`, generating thumbnails whose longest edge
    /// is at most `max_edge` pixels.
    pub fn new(root: impl Into<PathBuf>, max_edge: u32) -> Self {
        Self {
            root: root.into(),
            max_edge,
        }
    }

    /// The cache path for a content hash: `root/<first two hex>/<hex>.jpg`.
    pub fn path_for(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.root.join(&hex[0..2]).join(format!("{hex}.jpg"))
    }

    /// Whether a thumbnail already exists for a hash.
    pub fn exists(&self, hash: &ContentHash) -> bool {
        self.path_for(hash).is_file()
    }

    /// The longest edge of a thumbnail this cache makes.
    pub fn max_edge(&self) -> u32 {
        self.max_edge
    }

    /// Load a photo's thumbnail, if one has been made.
    ///
    /// For a pass that only ever looks at a small image — a CLIP-class model
    /// resizes everything to 224² — this is the same input for a fiftieth of
    /// the cost. Measured on a real 12-megapixel library: 151ms to decode the
    /// original, 3ms to decode the thumbnail, and the passes were decoding the
    /// original once each.
    pub fn load(&self, hash: &ContentHash) -> Option<image::DynamicImage> {
        let path = self.path_for(hash);
        path.is_file().then(|| crate::decode::open(&path).ok())?
    }

    /// Ensure a thumbnail exists for an already-decoded image; returns its path.
    pub fn ensure_from_image(&self, hash: &ContentHash, img: &DynamicImage) -> Result<PathBuf> {
        let path = self.path_for(hash);
        if !path.is_file() {
            self.write(&path, img)?;
        }
        Ok(path)
    }

    /// Ensure a thumbnail exists, decoding `original` if it is not cached yet.
    pub fn ensure_from_file(&self, hash: &ContentHash, original: &Path) -> Result<PathBuf> {
        let path = self.path_for(hash);
        if !path.is_file() {
            let img = crate::decode::open(original)
                .map_err(|e| Error::InvalidData(format!("decode {}: {e}", original.display())))?;
            self.write(&path, &img)?;
        }
        Ok(path)
    }

    fn write(&self, path: &Path, img: &DynamicImage) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Downscale to fit within the target; never upscale an already-small image.
        let thumb = if img.width() <= self.max_edge && img.height() <= self.max_edge {
            img.to_rgb8()
        } else {
            img.thumbnail(self.max_edge, self.max_edge).to_rgb8()
        };
        // Written beside the real path and renamed into place. Two importers
        // can be handed the same photo at the same moment — and a machine can
        // lose power mid-write — and either way what a reader finds is a whole
        // thumbnail or none, never half of one cached forever.
        let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = path.with_extension(format!("tmp{}-{seq}", std::process::id()));
        thumb
            .save_with_format(&temp, image::ImageFormat::Jpeg)
            .map_err(|e| Error::InvalidData(format!("write thumbnail {}: {e}", temp.display())))?;
        if let Err(e) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(Error::InvalidData(format!(
                "place thumbnail {}: {e}",
                path.display()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn generates_and_reuses_a_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::new(dir.path(), 64);
        let hash = ContentHash::from_bytes([0xAB; 32]);
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(500, 300, Rgb([120, 80, 40])));

        assert!(!cache.exists(&hash));
        let path = cache.ensure_from_image(&hash, &img).unwrap();
        assert!(path.is_file());
        assert!(cache.exists(&hash));

        // The thumbnail is downscaled within the max edge, preserving aspect ratio.
        let thumb = image::open(&path).unwrap();
        assert!(thumb.width() <= 64 && thumb.height() <= 64);
        assert!(thumb.width() > thumb.height()); // 500x300 -> landscape

        // Sharded path: root/ab/<hex>.jpg
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "ab");
    }
}
