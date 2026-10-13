//! A minimal, dependency-free migration runner keyed on SQLite's `user_version`.

use rusqlite::Connection;
use tessera_core::{Error, Result};

/// Ordered schema migrations. The resulting `user_version` is the migration's
/// index + 1, so appending a new entry is the only step needed to add a migration.
const MIGRATIONS: &[&str] = &[
    // v1 — INDEX layer (spec §7.1): the zero-AI free core schema.
    include_str!("sql/0001_index_layer.sql"),
    // v2 — job queue (spec §7.1 `job`): resumable background work.
    include_str!("sql/0002_job_queue.sql"),
    // v3 — re-key the FTS index by rowid so re-index deletes are O(1) (was O(n),
    //      making bulk ingest O(n^2)).
    include_str!("sql/0003_fts_rowid.sql"),
    // v4 — embedding vectors (spec §6.1): per-photo, per-model f32 blobs.
    include_str!("sql/0004_embeddings.sql"),
    // v5 — VLM captions (spec §6 Pass 3): per-photo, per-model narrative text,
    //      re-runnable by pass_version and folded into FTS.
    include_str!("sql/0005_captions.sql"),
    // v6 — BRAIN layer (spec §7.1, Pass 4): entities, events, rollups, and the
    //      schema for relationships/corrections.
    include_str!("sql/0006_brain.sql"),
    // v7 — OCR (spec §6 Pass 2): recognized text regions + per-photo scan
    //      markers, re-runnable by pass_version and folded into FTS.
    include_str!("sql/0007_ocr.sql"),
    // v8 — agent policy (spec §8): per-agent MCP tool grants + audit log.
    include_str!("sql/0008_mcp_policy.sql"),
    // v9 — faces (spec §6 Pass 2, Design Law 7): opt-in, local-only
    //      detections + embeddings, anonymous clusters, person labels.
    include_str!("sql/0009_faces.sql"),
    // v10 — tags (spec §7.1): AI object labels + user keywords, folded into
    //       FTS; object scans re-runnable by pass_version.
    include_str!("sql/0010_tags.sql"),
    // v11 — appearance (spec §6 Pass 2): aesthetic/quality scores, dominant
    //       colors, and screenshot/document classification. Colors and the
    //       non-photo kinds fold into FTS.
    include_str!("sql/0011_appearance.sql"),
    // v12 — derivation (spec §8.3): which photos were made from which, and
    //       by whom. Originals are never edited in place, so this is the
    //       thread back to the untouched frame.
    include_str!("sql/0012_derivation.sql"),
    // v13 — watched folders (spec §5.1): the places the daemon keeps an eye
    //       on so the library stays current on its own.
    include_str!("sql/0013_sources.sql"),
    // v14 — the timeline index (spec §16 Phase 1: browsing 50k smoothly):
    //       keyset paging over capture-or-import time, newest first.
    include_str!("sql/0014_timeline_index.sql"),
    // v15 — files we could not read (spec §5.1): recorded with the decoder
    //       version that failed, so a better decoder picks them all up again.
    include_str!("sql/0015_decode_failures.sql"),
    // v16 — library-level facts, starting with the decoder build that made
    //       the pixel-derived layers (spec §5.1).
    include_str!("sql/0016_library_meta.sql"),
    // v17 — the burst index: a timeline page asks which frames are in each
    //       burst it shows, and that was a full scan per question.
    include_str!("sql/0017_group_index.sql"),
    // v18 — vaults (spec §9.1): named containers the owner creates, locks and
    //       shares, replacing the single `photo.vaulted` boolean.
    include_str!("sql/0018_vaults.sql"),
    // v19 — where a place name came from: the bundled geocoder, or the
    //       address the capture app burnt into the frame.
    include_str!("sql/0019_place_source.sql"),
    // v20 — the address as read off the photo, kept apart from the name it
    //       is filed under, so its neighbours can correct the one without
    //       losing the other.
    include_str!("sql/0020_place_reading.sql"),
    // v21 — sharing between hubs: pinned peers, one-time invites, album
    //       shares with their role/content/memory dials, contributions, and
    //       the per-peer audit log (spec §9.2–§9.3).
    include_str!("sql/0021_sharing.sql"),
    // v22 — sharing through a relay while one side is offline: each shared
    //       album's queue and epoch keys, who holds them, what is already
    //       there, and the relay each peer said it uses (spec §9.3).
    include_str!("sql/0022_relay.sql"),
];

/// Apply every migration newer than the database's current `user_version`.
pub fn run(conn: &Connection) -> Result<()> {
    let current: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(Error::storage)?;
    let current = current as usize;

    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let version = i + 1;
        // Each migration is applied atomically, and `user_version` is bumped in the
        // same transaction so a crash mid-migration never leaves a half-applied schema.
        conn.execute_batch(&format!(
            "BEGIN;\n{sql}\nPRAGMA user_version = {version};\nCOMMIT;"
        ))
        .map_err(Error::storage)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Before v20 the reading and the name were one thing, written as
    /// `{county} County, {state}`; the migration splits it back out, and
    /// leaves the geocoder's names alone.
    #[test]
    fn v20_recovers_what_was_read_from_what_was_filed() {
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..19] {
            conn.execute_batch(sql).unwrap();
        }
        // Only the rows matter here, not the photos they would belong to.
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO location (photo_id, place_name, admin_area, place_source) VALUES
               (1, 'Sauget', 'St. Clair County, Illinois', 'photo'),
               (2, 'Shawneetown', 'Illinois', 'photo'),
               (3, 'Belleville', 'Illinois', 'geocoder');",
        )
        .unwrap();
        conn.execute_batch(MIGRATIONS[19]).unwrap();

        let rows: Vec<(i64, String, Option<String>, String)> = conn
            .prepare("SELECT photo_id, town, county, state FROM place_reading ORDER BY photo_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (
                    1,
                    "Sauget".into(),
                    Some("St. Clair".into()),
                    "Illinois".into()
                ),
                (2, "Shawneetown".into(), None, "Illinois".into()),
            ]
        );
    }
}
