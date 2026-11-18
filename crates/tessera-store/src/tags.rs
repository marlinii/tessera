//! SQLite implementation of [`TagStore`]. Tag writes re-index the photo's
//! FTS row, so labels are keyword-searchable immediately.

use rusqlite::params;
use tessera_core::{Error, NewTag, PhotoId, Result, Tag, TagCount, TagSource, TagStore, Timestamp};

use crate::sqlite::SqliteStore;

impl TagStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_objects(&self, pass_version: i64) -> Result<u64> {
        let reach = self.reach_sql("p", tessera_core::Capability::Tags);
        let conn = self.lock();
        conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active'
               -- Only photos this pass's brain may be given (see `reach_sql`).
               AND {reach}
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM object_scan s
                   WHERE s.photo_id = p.id AND s.pass_version >= ?1
               )"
            ),
            [pass_version],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn replace_ai_tags(&self, photo: PhotoId, pass_version: i64, tags: &[NewTag]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "DELETE FROM tag WHERE photo_id = ?1 AND source = 'ai'",
            [photo.0],
        )
        .map_err(Error::storage)?;
        for tag in tags {
            tx.execute(
                "INSERT OR REPLACE INTO tag (photo_id, tag, source, confidence, pass_version)
                 VALUES (?1, ?2, 'ai', ?3, ?4)",
                params![
                    photo.0,
                    tag.tag.to_lowercase(),
                    tag.confidence as f64,
                    pass_version
                ],
            )
            .map_err(Error::storage)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO object_scan (photo_id, pass_version, scanned_at)
             VALUES (?1, ?2, ?3)",
            params![photo.0, pass_version, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn add_user_tag(&self, photo: PhotoId, tag: &str) -> Result<()> {
        let normalized = tag.trim().to_lowercase();
        if normalized.is_empty() {
            return Err(Error::InvalidData("empty tag".into()));
        }
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO tag (photo_id, tag, source, confidence, pass_version)
             VALUES (?1, ?2, 'user', 1.0, 0)",
            params![photo.0, normalized],
        )
        .map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn remove_user_tag(&self, photo: PhotoId, tag: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM tag WHERE photo_id = ?1 AND tag = ?2 AND source = 'user'",
            params![photo.0, tag.trim().to_lowercase()],
        )
        .map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn tags_for(&self, photo: PhotoId) -> Result<Vec<Tag>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT tag, source, confidence FROM tag
                 WHERE photo_id = ?1
                 ORDER BY source DESC, confidence DESC, tag",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (tag, source, confidence) = r.map_err(Error::storage)?;
            out.push(Tag {
                photo_id: photo,
                tag,
                source: TagSource::parse(&source)?,
                confidence: confidence as f32,
            });
        }
        Ok(out)
    }

    fn photos_needing_objects(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>> {
        let reach = self.reach_sql("p", tessera_core::Capability::Tags);
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT p.id FROM photo p
                 WHERE p.status = 'active'
               -- Only photos this pass's brain may be given (see `reach_sql`).
               AND {reach}
                   -- A file this build cannot decode is not work, it is a
                   -- fact: leaving it in the queue means retrying it forever.
                   AND NOT EXISTS (
                       SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM object_scan s
                       WHERE s.photo_id = p.id AND s.pass_version >= ?1
                   )
                 ORDER BY p.id LIMIT ?2"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![pass_version, limit as i64], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn tag_counts(&self, limit: usize) -> Result<Vec<TagCount>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT tag, COUNT(DISTINCT photo_id) AS n FROM tag
                 GROUP BY tag ORDER BY n DESC, tag LIMIT ?1",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok(TagCount {
                    tag: r.get(0)?,
                    photos: r.get::<_, i64>(1)? as u64,
                })
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }
}
