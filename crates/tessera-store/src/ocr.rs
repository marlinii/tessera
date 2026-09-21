//! SQLite implementation of [`OcrStore`]. Writing a scan re-indexes the
//! photo's FTS row, so recognized text (equipment tags, signs, documents)
//! becomes keyword-searchable immediately.

use rusqlite::params;
use tessera_core::{Error, NewOcrRegion, OcrRegion, OcrStore, PhotoId, Result, Timestamp};

use crate::sqlite::SqliteStore;

impl OcrStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_ocr(&self, pass_version: i64) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active'
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM ocr_scan s
                   WHERE s.photo_id = p.id AND s.pass_version >= ?1
               )",
            [pass_version],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_ocr(&self, photo: PhotoId, pass_version: i64, regions: &[NewOcrRegion]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute("DELETE FROM ocr_text WHERE photo_id = ?1", [photo.0])
            .map_err(Error::storage)?;
        for (seq, region) in regions.iter().enumerate() {
            tx.execute(
                "INSERT INTO ocr_text (photo_id, seq, text, bbox, confidence)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    photo.0,
                    seq as i64,
                    region.text,
                    region.bbox,
                    region.confidence as f64
                ],
            )
            .map_err(Error::storage)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO ocr_scan (photo_id, pass_version, scanned_at)
             VALUES (?1, ?2, ?3)",
            params![photo.0, pass_version, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn ocr_for(&self, photo: PhotoId) -> Result<Vec<OcrRegion>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT text, bbox, confidence FROM ocr_text
                 WHERE photo_id = ?1 ORDER BY seq",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (text, bbox, confidence) = r.map_err(Error::storage)?;
            out.push(OcrRegion {
                photo_id: photo,
                text,
                bbox,
                confidence: confidence as f32,
            });
        }
        Ok(out)
    }

    fn photos_needing_ocr(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT p.id FROM photo p
                 WHERE p.status = 'active'
                   -- A file this build cannot decode is not work, it is a
                   -- fact: leaving it in the queue means retrying it forever.
                   AND NOT EXISTS (
                       SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM ocr_scan s
                       WHERE s.photo_id = p.id AND s.pass_version >= ?1
                   )
                 ORDER BY p.id LIMIT ?2",
            )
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

    fn photos_with_text(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(DISTINCT photo_id) FROM ocr_text", [], |r| {
                r.get(0)
            })
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}
