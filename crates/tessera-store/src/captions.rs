//! SQLite implementation of [`CaptionStore`]. Writing a caption re-indexes the
//! photo's FTS row, so descriptions become keyword-searchable immediately.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{Caption, CaptionStore, Error, PhotoId, Result, Timestamp};

use crate::sqlite::SqliteStore;

fn map_caption(row: &Row) -> rusqlite::Result<Caption> {
    Ok(Caption {
        photo_id: PhotoId(row.get(0)?),
        model: row.get(1)?,
        pass_version: row.get(2)?,
        text: row.get(3)?,
        created_at: Timestamp(row.get(4)?),
    })
}

impl CaptionStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_caption(&self, model: &str, pass_version: i64) -> Result<u64> {
        let reach = self.reach_sql("p", tessera_core::Capability::Descriptions);
        let conn = self.lock();
        conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active'
               -- Only photos this pass's brain may be given (see `reach_sql`).
               AND {reach}
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM caption c
                   WHERE c.photo_id = p.id AND c.model = ?1 AND c.pass_version >= ?2
               )"
            ),
            rusqlite::params![model, pass_version],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_caption(
        &self,
        photo: PhotoId,
        model: &str,
        pass_version: i64,
        text: &str,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO caption (photo_id, model, pass_version, text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![photo.0, model, pass_version, text, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn get_caption(&self, photo: PhotoId, model: &str) -> Result<Option<Caption>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT photo_id, model, pass_version, text, created_at
             FROM caption WHERE photo_id = ?1 AND model = ?2",
            params![photo.0, model],
            map_caption,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn captions_for(&self, photo: PhotoId) -> Result<Vec<Caption>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT photo_id, model, pass_version, text, created_at
                 FROM caption WHERE photo_id = ?1 ORDER BY model",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], map_caption)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn photos_needing_caption(
        &self,
        model: &str,
        pass_version: i64,
        limit: usize,
    ) -> Result<Vec<PhotoId>> {
        let reach = self.reach_sql("p", tessera_core::Capability::Descriptions);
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
                       SELECT 1 FROM caption c
                       WHERE c.photo_id = p.id AND c.model = ?1 AND c.pass_version >= ?2
                   )
                 ORDER BY p.id LIMIT ?3"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![model, pass_version, limit as i64], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn caption_count(&self, model: &str) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM caption WHERE model = ?1",
                params![model],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}
