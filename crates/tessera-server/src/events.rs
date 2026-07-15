//! Live events broadcast to SSE subscribers.

use serde::Serialize;

/// A live event emitted by the daemon over `GET /api/events`.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    /// A scan of `root` has begun.
    ScanStarted {
        /// The directory being scanned.
        root: String,
    },
    /// A photo was imported.
    PhotoImported {
        /// The new photo's id.
        id: i64,
        /// The source file path.
        path: String,
    },
    /// A file was skipped as an exact duplicate.
    PhotoSkipped {
        /// The source file path.
        path: String,
    },
    /// A file failed to ingest.
    PhotoFailed {
        /// The source file path.
        path: String,
        /// The error message.
        error: String,
    },
    /// A scan finished with these totals.
    ScanComplete {
        /// Newly imported photos.
        imported: u64,
        /// Files skipped as duplicates.
        skipped: u64,
        /// Files that errored.
        failed: u64,
    },
    /// The caption pass has begun over photos lacking descriptions.
    CaptionStarted {
        /// How many photos will be captioned.
        pending: u64,
    },
    /// A photo was captioned.
    PhotoCaptioned {
        /// The captioned photo's id.
        id: i64,
        /// The generated description.
        caption: String,
    },
    /// The caption pass finished.
    CaptionComplete {
        /// How many photos were captioned.
        captioned: u64,
    },
    /// The brain rebuild pass (spec §6 Pass 4) finished.
    BrainUpdated {
        /// Entities resolved.
        entities: u64,
        /// Events detected.
        events: u64,
        /// Rollups written.
        rollups: u64,
    },
}
