//! Recursive discovery of image files under a root directory.

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// Extensions treated as ingestible images.
const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif",
    // Camera RAW. Read through the preview the camera wrote (see
    // `crate::decode`); the RAW itself is never rewritten.
    "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef", "srw",
    "rwl", "3fr", "iiq",
];

/// Recursively collect image files under `root` (by extension), skipping entries
/// that cannot be read. Symlinks are not followed.
pub fn walk_images(root: &Path) -> Vec<PathBuf> {
    WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|p| is_image(p))
        .collect()
}

/// Whether a path has a recognized image extension (case-insensitive).
pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| IMAGE_EXTS.contains(&e.as_str()))
}
