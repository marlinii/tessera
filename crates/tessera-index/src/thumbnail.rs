//! On-disk thumbnail cache: small JPEG previews keyed by content hash.
//!
//! Thumbnails are sharded by the first two hex characters of their name to
//! keep directories small, and keyed by content hash so byte-identical files
//! (across paths) share one thumbnail.
//!
//! In an encrypted library each is sealed under the library's file key
//! (`tessera_core::sealed`) and named by a keyed hash of the content hash
//! (`root/3f/3f9a….thumb`), so a copy of the folder shows neither the
//! pictures nor which photos the library holds. Thumbnails made before the
//! library was encrypted (`root/ab/abcd….jpg`) are sealed in place by
//! [`ThumbnailCache::seal_earlier`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::DynamicImage;
use tessera_core::sealed::{is_sealed, FileKey};
use tessera_core::{ContentHash, Error, Result};

/// What a sealed thumbnail is bound to, so no other sealed file passes for one.
const PURPOSE: &[u8] = b"thumbnail";

/// Default longest-edge size for generated thumbnails.
pub const DEFAULT_MAX_EDGE: u32 = 384;

/// A content-addressed thumbnail cache on the filesystem.
#[derive(Clone, Debug)]
pub struct ThumbnailCache {
    root: PathBuf,
    max_edge: u32,
    /// The library's file key, in an encrypted library.
    key: Option<Arc<FileKey>>,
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
            key: None,
        }
    }

    /// Seal every thumbnail under `key` — an encrypted library's file key.
    pub fn with_key(mut self, key: Option<FileKey>) -> Self {
        self.key = key.map(Arc::new);
        self
    }

    /// Whether thumbnails are sealed.
    pub fn sealed(&self) -> bool {
        self.key.is_some()
    }

    /// The cache path for a content hash: `root/<first two>/<name>.thumb`
    /// when sealed, `root/<first two hex>/<hex>.jpg` when not.
    pub fn path_for(&self, hash: &ContentHash) -> PathBuf {
        match &self.key {
            Some(key) => {
                let name = key.name(&hash.to_hex());
                self.root.join(&name[0..2]).join(format!("{name}.thumb"))
            }
            None => self.unsealed_path(hash),
        }
    }

    fn unsealed_path(&self, hash: &ContentHash) -> PathBuf {
        let hex = hash.to_hex();
        self.root.join(&hex[0..2]).join(format!("{hex}.jpg"))
    }

    /// A thumbnail's JPEG bytes, opened, if one has been made.
    pub fn bytes(&self, hash: &ContentHash) -> Option<Vec<u8>> {
        let data = std::fs::read(self.path_for(hash)).ok()?;
        match &self.key {
            Some(key) => key.open(PURPOSE, &data).ok(),
            None => Some(data),
        }
    }

    /// A photo's thumbnail as JPEG bytes, made from `original` first if it
    /// has not been.
    pub fn jpeg_from_file(&self, hash: &ContentHash, original: &Path) -> Result<Vec<u8>> {
        self.ensure_from_file(hash, original)?;
        self.bytes(hash)
            .ok_or_else(|| Error::InvalidData("a thumbnail that does not open".into()))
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
        let bytes = self.bytes(hash)?;
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()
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
        let mut jpeg = std::io::Cursor::new(Vec::new());
        thumb
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .map_err(|e| Error::InvalidData(format!("encode thumbnail: {e}")))?;
        let bytes = match &self.key {
            Some(key) => key.seal(PURPOSE, jpeg.get_ref())?,
            None => jpeg.into_inner(),
        };
        self.place(path, &bytes)
    }

    /// Write `bytes` beside `path` and rename them into place.
    fn place(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = path.with_extension(format!("tmp{}-{seq}", std::process::id()));
        std::fs::write(&temp, bytes)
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

impl ThumbnailCache {
    /// Seal the thumbnails made before the library was encrypted: each is
    /// sealed under its new name, and the old file overwritten and
    /// removed. Returns how many. Does nothing in a library that is not
    /// encrypted.
    pub fn seal_earlier(&self) -> Result<usize> {
        let Some(key) = &self.key else {
            return Ok(0);
        };
        let Ok(shards) = std::fs::read_dir(&self.root) else {
            return Ok(0);
        };
        let mut sealed = 0;
        for shard in shards.flatten() {
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let old = file.path();
                if old.extension().and_then(|e| e.to_str()) != Some("jpg") {
                    continue;
                }
                let Some(hash) = old
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| ContentHash::from_hex(s).ok())
                else {
                    continue;
                };
                let Ok(data) = std::fs::read(&old) else {
                    continue;
                };
                let new = self.path_for(&hash);
                if !is_sealed(&data) && !new.is_file() {
                    if let Some(parent) = new.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    self.place(&new, &key.seal(PURPOSE, &data)?)?;
                }
                // Overwritten before it is removed.
                std::fs::write(&old, vec![0u8; data.len()])?;
                std::fs::remove_file(&old)?;
                sealed += 1;
            }
        }
        Ok(sealed)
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

    #[test]
    fn a_sealed_cache_shows_neither_pictures_nor_which_photos() {
        let dir = tempfile::tempdir().unwrap();
        let hash = ContentHash::from_bytes([0xCD; 32]);
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(80, 60, Rgb([10, 200, 30])));
        // Made before the library was encrypted.
        let plain = ThumbnailCache::new(dir.path(), 64);
        let old = plain.ensure_from_image(&hash, &img).unwrap();

        let cache =
            ThumbnailCache::new(dir.path(), 64).with_key(Some(FileKey::from_bytes([3; 32])));
        assert_eq!(cache.seal_earlier().unwrap(), 1);
        assert!(!old.exists());
        let path = cache.path_for(&hash);
        assert!(!path.to_string_lossy().contains(&hash.to_hex()));
        let on_disk = std::fs::read(&path).unwrap();
        assert!(is_sealed(&on_disk));
        assert!(image::load_from_memory(&on_disk).is_err());
        let back = cache.load(&hash).unwrap();
        assert_eq!((back.width(), back.height()), (64, 48));

        // New ones are sealed as they are made, and read back whole.
        let other = ContentHash::from_bytes([0xEF; 32]);
        cache.ensure_from_image(&other, &img).unwrap();
        assert!(is_sealed(&std::fs::read(cache.path_for(&other)).unwrap()));
        assert!(image::load_from_memory(&cache.bytes(&other).unwrap()).is_ok());
        // Another library's key opens none of them.
        let stranger =
            ThumbnailCache::new(dir.path(), 64).with_key(Some(FileKey::from_bytes([4; 32])));
        assert!(stranger.load(&other).is_none());
    }
}
