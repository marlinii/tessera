//! The resumable ingest pipeline: walk → enqueue → drain, one file at a time.

use std::path::Path;

use tessera_core::{JobStore, NewPhoto, PhotoId, PhotoStatus, PhotoStore, Result};

use crate::exif::read_exif;
use crate::geocode::ReverseGeocoder;
use crate::hash::{content_hash_file, perceptual_hash};
use crate::thumbnail::ThumbnailCache;
use crate::walk::walk_images;

/// The job kind used for ingestion work.
pub const INGEST_KIND: &str = "ingest";

/// The result of ingesting a single file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// A new photo was imported with this id.
    Imported(PhotoId),
    /// The file's content hash already existed; nothing was inserted.
    SkippedDuplicate,
    /// These bytes were already in the library, under a path that no longer
    /// exists: the file moved, and the photo followed it.
    Moved(PhotoId),
}

/// Aggregate results of a scan or drain.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ScanStats {
    /// Newly imported photos.
    pub imported: u64,
    /// Photos whose file moved and was followed to its new path.
    pub moved: u64,
    /// Files skipped as exact duplicates.
    pub skipped: u64,
    /// Files that errored during ingestion.
    pub failed: u64,
}

/// A per-file progress event emitted during ingestion (for live UIs / event streams).
#[derive(Clone, Debug)]
pub enum Progress {
    /// A photo's file moved, and the library followed it.
    Moved {
        /// The photo that moved.
        id: PhotoId,
        /// Its new path.
        path: String,
    },
    /// A file was imported as a new photo.
    Imported {
        /// The new photo's id.
        id: PhotoId,
        /// The source file path.
        path: String,
    },
    /// A file was skipped as an exact duplicate.
    Skipped {
        /// The source file path.
        path: String,
    },
    /// A file failed to ingest.
    Failed {
        /// The source file path.
        path: String,
        /// The error message.
        error: String,
    },
}

/// Drives ingestion over any store implementing both the photo and job traits.
#[derive(Debug)]
pub struct Indexer<'a, S> {
    store: &'a S,
    geocoder: ReverseGeocoder,
    thumbnails: Option<ThumbnailCache>,
}

impl<'a, S> Indexer<'a, S>
where
    S: PhotoStore + JobStore,
{
    /// Create an indexer over `store`, using the bundled reverse geocoder.
    pub fn new(store: &'a S) -> Self {
        Self {
            store,
            geocoder: ReverseGeocoder::bundled(),
            thumbnails: None,
        }
    }

    /// Create an indexer with a custom reverse geocoder (e.g. a larger dataset).
    pub fn with_geocoder(store: &'a S, geocoder: ReverseGeocoder) -> Self {
        Self {
            store,
            geocoder,
            thumbnails: None,
        }
    }

    /// Attach a thumbnail cache so ingested photos get a cached preview generated.
    pub fn with_thumbnails(mut self, cache: ThumbnailCache) -> Self {
        self.thumbnails = Some(cache);
        self
    }

    /// Walk `root`, enqueue an ingest job per discovered image, then drain the queue.
    pub fn scan(&self, root: impl AsRef<Path>) -> Result<ScanStats> {
        self.scan_with(root, |_| {})
    }

    /// Like [`Indexer::scan`], reporting per-file [`Progress`] to `on_progress`.
    pub fn scan_with(
        &self,
        root: impl AsRef<Path>,
        on_progress: impl FnMut(Progress),
    ) -> Result<ScanStats> {
        // Recover anything left `running` by a previous crashed run.
        self.store.requeue_stale_running(INGEST_KIND)?;
        let paths: Vec<String> = walk_images(root.as_ref())
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.store.enqueue_batch(INGEST_KIND, &paths)?;
        self.drain_with(on_progress)
    }

    /// Process pending ingest jobs until the queue is empty. Safe to call after a
    /// crash or restart — persisted jobs resume from where they stopped.
    pub fn drain(&self) -> Result<ScanStats> {
        self.drain_with(|_| {})
    }

    /// Like [`Indexer::drain`], reporting per-file [`Progress`] to `on_progress`.
    pub fn drain_with(&self, mut on_progress: impl FnMut(Progress)) -> Result<ScanStats> {
        let mut stats = ScanStats::default();
        while let Some(job) = self.store.claim_next(INGEST_KIND)? {
            match self.ingest_file(Path::new(&job.payload)) {
                Ok(Outcome::Imported(id)) => {
                    stats.imported += 1;
                    on_progress(Progress::Imported {
                        id,
                        path: job.payload.clone(),
                    });
                    self.store.complete(job.id)?;
                }
                Ok(Outcome::Moved(id)) => {
                    stats.moved += 1;
                    on_progress(Progress::Moved {
                        id,
                        path: job.payload.clone(),
                    });
                    self.store.complete(job.id)?;
                }
                Ok(Outcome::SkippedDuplicate) => {
                    stats.skipped += 1;
                    on_progress(Progress::Skipped {
                        path: job.payload.clone(),
                    });
                    self.store.complete(job.id)?;
                }
                Err(e) => {
                    stats.failed += 1;
                    on_progress(Progress::Failed {
                        path: job.payload.clone(),
                        error: e.to_string(),
                    });
                    self.store.fail(job.id, &e.to_string(), false)?;
                }
            }
        }
        Ok(stats)
    }

    /// Ingest one file: hash, dedup, decode (dimensions + perceptual hash), extract
    /// EXIF, then persist the photo plus its location and EXIF facts.
    pub fn ingest_file(&self, path: &Path) -> Result<Outcome> {
        let content_hash = content_hash_file(path)?;
        if let Some(existing) = self.store.find_by_content_hash(&content_hash)? {
            // Same bytes, and the path we knew them by is gone: this is the
            // same photo, moved. Following it keeps one photo one row —
            // re-importing would leave the owner with a ghost and a twin.
            if existing.file_path != path.to_string_lossy()
                && !Path::new(&existing.file_path).exists()
            {
                self.store
                    .set_file_path(existing.id, &path.to_string_lossy())?;
                self.store.set_status(existing.id, PhotoStatus::Active)?;
                return Ok(Outcome::Moved(existing.id));
            }
            return Ok(Outcome::SkippedDuplicate);
        }

        let bytes = std::fs::read(path)?;
        let exif = read_exif(&bytes);

        let mut new = NewPhoto::new(content_hash, path.to_string_lossy(), mime_for(path));
        new.taken_at = exif.taken_at;
        // Decode for dimensions + perceptual hash; tolerate undecodable/unsupported files.
        if let Ok(img) = image::load_from_memory(&bytes) {
            new.width = Some(img.width());
            new.height = Some(img.height());
            new.phash = Some(perceptual_hash(&img));
            // The image is already decoded here, so quality (spec §6 Pass 1)
            // costs one more pass over pixels rather than another decode.
            new.quality = Some(crate::quality::measure(&img));
            if let Some(cache) = &self.thumbnails {
                // Best-effort: a thumbnail failure must not fail ingestion.
                let _ = cache.ensure_from_image(&content_hash, &img);
            }
        }

        let id = self.store.insert_photo(&new)?;
        if let Some(mut location) = exif.location {
            self.geocoder.enrich(&mut location);
            self.store.set_location(id, &location)?;
        }
        if !exif.entries.is_empty() {
            self.store.add_exif(id, &exif.entries)?;
        }
        Ok(Outcome::Imported(id))
    }
}

/// Best-effort MIME type from a file extension.
fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("webp") => "image/webp",
        Some("heic" | "heif") => "image/heic",
        _ => "application/octet-stream",
    }
}
