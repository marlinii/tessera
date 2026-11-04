//! Storage traits. Backends live behind these so the same callers run on SQLite
//! (personal) or Postgres (enterprise) without change — spec §4, Design Law 11.

use crate::error::Result;
use crate::hash::{ContentHash, Phash};
use crate::model::{
    Album, AlbumId, ExifEntry, Location, NewAlbum, NewPhoto, Photo, PhotoId, PhotoStatus,
    SensitivityTier, Timestamp,
};

/// A near-duplicate match: a photo and its Hamming distance from the query hash.
#[derive(Clone, PartialEq, Debug)]
pub struct NearDuplicate {
    /// The matched photo.
    pub photo: Photo,
    /// Bit distance from the query perceptual hash (0 = identical).
    pub distance: u32,
}

/// The core photo index.
pub trait PhotoStore {
    /// Insert a photo and return its new id. Also updates the full-text index.
    fn insert_photo(&self, new: &NewPhoto) -> Result<PhotoId>;

    /// Fetch a photo by id.
    fn get_photo(&self, id: PhotoId) -> Result<Option<Photo>>;

    /// Exact-duplicate lookup by BLAKE3 content hash.
    fn find_by_content_hash(&self, hash: &ContentHash) -> Result<Option<Photo>>;

    /// Near-duplicate lookup by perceptual hash within `max_distance` bits, closest first.
    fn find_near_duplicates(&self, phash: Phash, max_distance: u32) -> Result<Vec<NearDuplicate>>;

    /// Full-text search over indexed photo text (filename, place, EXIF); ids by relevance.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<PhotoId>>;

    /// Attach or replace a photo's reverse-geocoded location.
    fn set_location(&self, photo: PhotoId, location: &Location) -> Result<()>;

    /// Append EXIF entries for a photo.
    fn add_exif(&self, photo: PhotoId, entries: &[ExifEntry]) -> Result<()>;

    /// Total number of photos (any status).
    fn count(&self) -> Result<u64>;

    /// All active photos with a known capture time, ordered by capture time.
    ///
    /// Used by the burst / Live-Photo grouping pass; may be large (batch use).
    fn list_active_by_time(&self) -> Result<Vec<Photo>>;

    /// One page of the timeline, newest first, including photos with no
    /// capture date (ordered by when they arrived instead).
    ///
    /// `before` is the `(sort_key, id)` of the last row of the previous page —
    /// a keyset cursor rather than an offset, so paging stays O(page) at any
    /// depth and photos cannot be skipped or repeated when the library changes
    /// underneath the reader.
    fn timeline_page(
        &self,
        before: Option<(Timestamp, PhotoId)>,
        limit: usize,
    ) -> Result<Vec<Photo>>;

    /// How many photos are on the timeline (active, any date).
    fn count_active(&self) -> Result<u64>;

    /// All active photos, dated ones first in capture order, undated last.
    ///
    /// Used by whole-library passes that must see undated photos too (e.g.
    /// Pass 4 entity resolution); may be large (batch use).
    fn list_active(&self) -> Result<Vec<Photo>>;

    /// Set a photo's burst / Live-Photo group id (`live_photo_pair_id`).
    fn set_live_photo_pair(&self, photo: PhotoId, group: &str) -> Result<()>;

    /// Find a photo by the path it was imported from.
    fn find_by_path(&self, file_path: &str) -> Result<Option<Photo>>;

    /// Point a photo row at a new path, for when a file moves on disk.
    fn set_file_path(&self, photo: PhotoId, file_path: &str) -> Result<()>;

    /// Set a photo's lifecycle status — notably `Missing` when the file it was
    /// imported from is no longer there. The row stays: losing track of a file
    /// is not the same as the owner deleting a photo.
    fn set_status(&self, photo: PhotoId, status: PhotoStatus) -> Result<()>;

    /// Set a photo's capture time. A derived image (spec §8.3) inherits the
    /// moment its source was taken, so an edit sits beside the original in
    /// the timeline instead of claiming to be new.
    fn set_taken_at(&self, photo: PhotoId, taken_at: Option<Timestamp>) -> Result<()>;

    /// Set a photo's sensitivity tier (spec §9.1) — user override or Pass 2
    /// auto-tiering. Vaulting stays a separate, manual act.
    fn set_sensitivity(&self, photo: PhotoId, tier: SensitivityTier) -> Result<()>;

    /// The best frame of a burst / Live-Photo group by measured quality
    /// (spec §6 Pass 1) — the one worth keeping when a dozen near-identical
    /// frames are the same moment. `None` if the group is empty or nothing in
    /// it was ever measured.
    ///
    /// A vaulted frame is never the keeper: the keeper is what stands for the
    /// burst everywhere the burst is shown, and a vaulted photo is shown
    /// nowhere (Design Law 6).
    fn best_in_group(&self, group: &str) -> Result<Option<PhotoId>>;

    /// The photo ids in a burst / Live-Photo group, in capture order.
    ///
    /// Active and un-vaulted only, which is also what makes this a count: a
    /// burst is as big as the frames that can be opened, not as big as the
    /// rows that mention it.
    fn photos_in_group(&self, group: &str) -> Result<Vec<PhotoId>>;

    /// A photo's reverse-geocoded location, if any.
    fn get_location(&self, photo: PhotoId) -> Result<Option<Location>>;

    /// A photo's EXIF entries, ordered by key.
    fn list_exif(&self, photo: PhotoId) -> Result<Vec<ExifEntry>>;
}

/// Album structures — manual, smart, and shared (spec §7.1).
pub trait AlbumStore {
    /// All albums, ordered by name.
    fn list_albums(&self) -> Result<Vec<Album>>;

    /// Create an album and return its id.
    fn create_album(&self, new: &NewAlbum) -> Result<AlbumId>;

    /// Fetch an album by id.
    fn get_album(&self, id: AlbumId) -> Result<Option<Album>>;

    /// Add a photo to an album (idempotent). Fails if either does not exist.
    fn add_photo_to_album(
        &self,
        album: AlbumId,
        photo: PhotoId,
        added_by: Option<&str>,
    ) -> Result<()>;

    /// List a album's photo ids in insertion order.
    fn album_photos(&self, album: AlbumId) -> Result<Vec<PhotoId>>;

    /// Take a photo out of an album. The photo stays in the library.
    /// `false` if it was not in the album.
    fn remove_photo_from_album(&self, album: AlbumId, photo: PhotoId) -> Result<bool>;
}

/// Whether the owner has set this photo's sensitivity tier themselves — so
/// no pass second-guesses them, a "not sensitive" included (spec §9.1:
/// tiers are automatic, *and overridable*).
pub fn owner_tiered<S: crate::brain::BrainStore + ?Sized>(
    store: &S,
    photo: crate::model::PhotoId,
) -> crate::error::Result<bool> {
    let target = crate::brain::sensitivity_target(photo);
    Ok(store
        .corrections_for(&target)?
        .iter()
        .any(|c| c.target == target))
}
