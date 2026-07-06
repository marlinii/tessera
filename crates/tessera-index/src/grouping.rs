//! Burst and Live-Photo grouping: cluster photos taken close together in time
//! (and visually similar) into a shared group via `live_photo_pair_id`.
//!
//! True Live-Photo pairing (still + motion video) needs video ingest and is
//! deferred; time+pHash burst grouping is the Phase 1 primitive.

use tessera_core::{Photo, PhotoStore, Result};

/// Default time gap (ms) within which consecutive photos may belong to one burst.
pub const DEFAULT_WINDOW_MS: i64 = 2_000;

/// Default maximum perceptual-hash distance for two frames to count as one burst.
pub const DEFAULT_MAX_PHASH: u32 = 16;

/// Group time-adjacent, visually similar photos into bursts, writing a shared
/// `live_photo_pair_id` to each member. Returns the number of groups formed.
///
/// Photos without a capture time are ignored (they cannot be time-ordered).
pub fn group_bursts<S: PhotoStore>(store: &S, window_ms: i64, max_phash: u32) -> Result<usize> {
    let photos = store.list_active_by_time()?;
    let mut groups = 0;
    let mut i = 0;
    while i < photos.len() {
        let mut j = i + 1;
        while j < photos.len() && same_burst(&photos[j - 1], &photos[j], window_ms, max_phash) {
            j += 1;
        }
        if j - i > 1 {
            let group_id = format!("burst:{}", photos[i].id.0);
            for p in &photos[i..j] {
                store.set_live_photo_pair(p.id, &group_id)?;
            }
            groups += 1;
        }
        i = j;
    }
    Ok(groups)
}

/// Whether two consecutive (time-ordered) photos belong to the same burst.
fn same_burst(a: &Photo, b: &Photo, window_ms: i64, max_phash: u32) -> bool {
    let (Some(ta), Some(tb)) = (a.taken_at, b.taken_at) else {
        return false;
    };
    if tb.0 - ta.0 > window_ms {
        return false;
    }
    match (a.phash, b.phash) {
        (Some(pa), Some(pb)) => pa.hamming_distance(pb) <= max_phash,
        // Without perceptual hashes to compare, time proximity alone groups them.
        _ => true,
    }
}
