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
    /// A file was imported but its pixels could not be read by this build.
    PhotoUnreadable {
        /// The photo row it occupies.
        id: i64,
        /// The file's path.
        path: String,
    },
    /// A photo's file moved on disk and the library followed it.
    PhotoMoved {
        /// The photo that moved.
        id: i64,
        /// Its new path.
        path: String,
    },
    /// A photo's file is no longer where it was imported from.
    PhotoMissing {
        /// The photo whose file went away.
        id: i64,
        /// The path it was last known at.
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
        /// Photos followed to a new path.
        moved: u64,
        /// Imported but unreadable by this build.
        unreadable: u64,
        /// Files skipped as duplicates.
        skipped: u64,
        /// Files that errored.
        failed: u64,
    },
    /// Every photo now has a semantic embedding.
    EmbedComplete {
        /// How many were embedded in this run.
        embedded: u64,
    },
    /// Frames taken moments apart were grouped into bursts.
    BurstsGrouped {
        /// How many groups exist after this pass.
        groups: u64,
    },
    /// Places misread off photos were re-spelled by the photos around them.
    PlacesCorroborated {
        /// How many photos were re-filed under a corrected name.
        refiled: u64,
    },
    /// The OCR pass has begun over photos lacking an up-to-date scan.
    OcrStarted {
        /// How many photos will be scanned.
        pending: u64,
    },
    /// Text was recognized in a photo.
    PhotoTextFound {
        /// The photo's id.
        id: i64,
        /// The recognized lines, joined for display.
        text: String,
    },
    /// The OCR pass finished.
    OcrComplete {
        /// Photos scanned (including those with no text).
        scanned: u64,
        /// Photos where text was found.
        with_text: u64,
        /// Photos auto-promoted to the sensitive tier (spec §9.1).
        tiered_sensitive: u64,
    },
    /// The appearance pass has begun over photos lacking an up-to-date
    /// analysis.
    AppearanceStarted {
        /// How many photos will be analyzed.
        pending: u64,
    },
    /// The appearance pass finished.
    AppearanceComplete {
        /// Photos analyzed.
        analyzed: u64,
        /// Photos classified as screenshots.
        screenshots: u64,
        /// Photos classified as documents.
        documents: u64,
        /// Photos auto-promoted to the sensitive tier (spec §9.1).
        tiered_sensitive: u64,
    },
    /// The object pass has begun over photos lacking an up-to-date scan.
    ObjectsStarted {
        /// How many photos will be scanned.
        pending: u64,
    },
    /// The object pass finished.
    ObjectsComplete {
        /// Photos scanned (including those with no detections).
        scanned: u64,
        /// Photos with at least one detection.
        tagged: u64,
        /// Labels written.
        labels: u64,
    },
    /// The (opt-in) face pass has begun over photos lacking a scan.
    FacesStarted {
        /// How many photos will be scanned.
        pending: u64,
    },
    /// The face pass finished.
    FacesComplete {
        /// Photos scanned (including those with no faces).
        scanned: u64,
        /// Faces detected.
        faces: u64,
        /// Total anonymous person clusters after clustering.
        clusters: u64,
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
    /// An agent asked the GUI to show something (spec §8.3). The payload is
    /// the MCP `View`, tagged by `view` so the GUI can switch on it.
    Present {
        /// Which agent is driving, so the owner can see who took the wheel.
        agent: String,
        /// The view to show.
        view: serde_json::Value,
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
