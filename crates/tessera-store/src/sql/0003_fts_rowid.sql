-- Migration 0003 — key the full-text index by rowid (= photo id)
--
-- The v1 photo_fts used an UNINDEXED `photo_id` column, so `DELETE ... WHERE
-- photo_id = ?` during re-index full-scanned the FTS table — O(n) per write, i.e.
-- O(n^2) bulk ingest. FTS5 rows are addressed by rowid, so keying the index by
-- rowid = photo.id makes re-index deletes O(1).

DROP TABLE photo_fts;
CREATE VIRTUAL TABLE photo_fts USING fts5 (body);

-- Repopulate from existing rows: filename/path + place + EXIF values.
INSERT INTO photo_fts (rowid, body)
SELECT
    p.id,
    p.file_path
        || COALESCE(
            (SELECT ' ' || COALESCE(l.place_name, '') || ' ' || COALESCE(l.admin_area, '')
                    || ' ' || COALESCE(l.country, '')
             FROM location l WHERE l.photo_id = p.id),
            '')
        || COALESCE(
            (SELECT ' ' || group_concat(e.value, ' ') FROM exif e WHERE e.photo_id = p.id),
            '')
FROM photo p;
