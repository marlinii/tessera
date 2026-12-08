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
    // v23 — a share holds a scope rather than an album: selections in and
    //       out, the name its peer sees, the album contributions land in;
    //       the relay's bookkeeping filed by scope (spec §9.2).
    include_str!("sql/0023_share_scope.sql"),
    // v24 — the old record of who a vault is shared with goes: a vault is
    //       shared by a share whose scope names it.
    include_str!("sql/0024_vault_share_gone.sql"),
    // v25 — whether a share's peer may let its agents search it (§8.7).
    include_str!("sql/0025_share_agents.sql"),
    // v26 — spaces: an album several peers look at and add to, each through
    //       a share of their own (§9.4).
    include_str!("sql/0026_spaces.sql"),
    // v27 — removals asked of an offline space owner, as the asker keeps
    //       them until the owner has decided (§9.4).
    include_str!("sql/0027_pending_removals.sql"),
    // v28 — which photos the owner has opened, for "forgotten gems" (§10.4).
    include_str!("sql/0028_photo_views.sql"),
    // v29 — people in a share's scope: confirmed faces and stable person
    //       keys (§9.2, Design Law 7).
    include_str!("sql/0029_people_in_scope.sql"),
    // v30 — the frame each face scan looked at, so people are carried
    //       across a re-detection by where their faces are (§6 Pass 2).
    include_str!("sql/0030_faces_carry_over.sql"),
    // v31 — a space of someone: the person it is of, and what was taken
    //       out of it (§9.4, §10.5).
    include_str!("sql/0031_people_in_spaces.sql"),
    // v32 — the photograph inside a screenshot, and what the owner made of
    //       it (§10.4).
    include_str!("sql/0032_rescued_from_screenshots.sql"),
    // v33 — each agent's own sign-in for MCP over HTTP, kept as a hash
    //       (§8).
    include_str!("sql/0033_agent_tokens.sql"),
    // v34 — what was left on which relay, for hubs that use more than one
    //       (§9.3).
    include_str!("sql/0034_relay_per_relay.sql"),
    // v35 — which paired hub is whose: face-layer data (§9.3, Law 7).
    include_str!("sql/0035_peer_person.sql"),
    // v36 — the record of face data destroyed: dates and counts only, kept
    //       through turning faces off, as proof the retention schedule ran.
    include_str!("sql/0036_face_destruction.sql"),
    // v37 — content receipts: the hub's signed word that a file with this
    //       content was in the library at this time (§14.1).
    include_str!("sql/0037_receipts.sql"),
    // v38 — what made a derived image: the model, whether it generated
    //       pixels, whether the file carries a C2PA manifest (§11, Law 8).
    include_str!("sql/0038_made.sql"),
    // v39 — AI brains the owner adds, what each does, and every photo sent
    //       off this computer.
    include_str!("sql/0039_ai_brains.sql"),
    include_str!("sql/0040_keep_location.sql"),
    include_str!("sql/0041_phones.sql"),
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

    /// v23 rebuilds `share` under live foreign keys, the way `run` applies
    /// it. Every share keeps its id, peer, dials and history; its album
    /// becomes its scope, its name and its landing; contributions still
    /// point at it; and an id once handed out is not handed out again.
    #[test]
    fn v23_turns_each_album_share_into_a_scope_and_keeps_its_history() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for (i, sql) in MIGRATIONS[..22].iter().enumerate() {
            conn.execute_batch(&format!(
                "BEGIN;\n{sql}\nPRAGMA user_version = {};\nCOMMIT;",
                i + 1
            ))
            .unwrap();
        }
        conn.execute_batch(
            "INSERT INTO photo (id, content_hash, file_path, imported_at, mime)
               VALUES (1, x'01', '/a.jpg', 0, 'image/jpeg');
             INSERT INTO album (id, name) VALUES (7, 'Job 42');
             INSERT INTO peer (id, endpoint, name, paired_at) VALUES (1, 'k', 'Crew', 0);
             INSERT INTO share (id, album_id, peer_id, role, content, memory, created_at)
               VALUES (1, 7, 1, 'contribute', 'thumbnails', 'facts', 5);
             INSERT INTO share (id, album_id, peer_id, role, content, memory, created_at, revoked_at)
               VALUES (3, 7, 1, 'view', 'full', 'rich', 6, 9);
             INSERT INTO contribution (photo_id, peer_id, share_id, received_at) VALUES (1, 1, 1, 8);
             INSERT INTO relay_collection (album_id, queue, naming_key, epoch) VALUES (7, 'c-q', x'00', 2);
             INSERT INTO relay_epoch (album_id, epoch, preview_key, original_key, created_at)
               VALUES (7, 2, x'01', x'02', 0);
             INSERT INTO relay_holder (album_id, endpoint, content) VALUES (7, 'k', 'thumbnails');
             INSERT INTO relay_blob (album_id, name, epoch, digest, size) VALUES (7, 'n', 2, 'd', 1);",
        )
        .unwrap();
        run(&conn).unwrap();

        type Row = (i64, String, String, Option<i64>, String, Option<i64>);
        let shares: Vec<Row> = conn
            .prepare(
                "SELECT id, name, scope, landing_album, role, revoked_at FROM share ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(shares.len(), 2);
        assert_eq!(shares[0].0, 1);
        assert_eq!(shares[0].1, "Job 42");
        let scope: tessera_core::Scope = serde_json::from_str(&shares[0].2).unwrap();
        assert_eq!(scope, tessera_core::Scope::album(tessera_core::AlbumId(7)));
        assert_eq!(shares[0].3, Some(7));
        assert_eq!(shares[0].4, "contribute");
        assert_eq!(
            (shares[1].0, shares[1].5),
            (3, Some(9)),
            "revoked stays revoked"
        );

        let contributed: i64 = conn
            .query_row(
                "SELECT share_id FROM contribution WHERE photo_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(contributed, 1);
        let fk: i64 = conn
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(fk, 0);

        // Id 3 was handed out; the next share is not 3, nor 2.
        conn.execute(
            "INSERT INTO share (peer_id, name, scope, role, content, memory, created_at)
             VALUES (1, 'n', '{}', 'view', 'none', 'none', 0)",
            [],
        )
        .unwrap();
        assert_eq!(conn.last_insert_rowid(), 4);

        // The relay's rows are filed under the album's scope key, unchanged.
        let key = tessera_core::Scope::album(tessera_core::AlbumId(7)).key();
        for table in [
            "relay_collection",
            "relay_epoch",
            "relay_holder",
            "relay_blob",
        ] {
            let n: i64 = conn
                .query_row(
                    &format!("SELECT count(*) FROM {table} WHERE collection = ?1"),
                    [&key],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "{table}");
        }
    }
}
