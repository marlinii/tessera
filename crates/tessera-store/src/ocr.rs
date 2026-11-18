//! SQLite implementation of [`OcrStore`]. Writing a scan re-indexes the
//! photo's FTS row, so recognized text (equipment tags, signs, documents)
//! becomes keyword-searchable immediately.

use rusqlite::params;
use tessera_core::{
    Error, NewOcrRegion, OcrRegion, OcrStore, PhotoId, PlaceReading, Result, StoredPlaceReading,
    Timestamp,
};

use crate::sqlite::SqliteStore;

impl OcrStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_ocr(&self, pass_version: i64) -> Result<u64> {
        let reach = self.reach_sql("p", tessera_core::Capability::Text);
        let conn = self.lock();
        conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active'
               -- Only photos this pass's brain may be given (see `reach_sql`).
               AND {reach}
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM ocr_scan s
                   WHERE s.photo_id = p.id AND s.pass_version >= ?1
               )"
            ),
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
        let reach = self.reach_sql("p", tessera_core::Capability::Text);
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
                       SELECT 1 FROM ocr_scan s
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

    fn photos_with_text(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(DISTINCT photo_id) FROM ocr_text", [], |r| {
                r.get(0)
            })
            .map_err(Error::storage)?;
        Ok(n as u64)
    }

    fn put_place_reading(&self, photo: PhotoId, reading: &PlaceReading) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO place_reading (photo_id, town, county, state)
             VALUES (?1, ?2, ?3, ?4)",
            params![photo.0, reading.town, reading.county, reading.state],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn place_readings(&self) -> Result<Vec<StoredPlaceReading>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT r.photo_id, r.town, r.county, r.state,
                        l.lat, l.lon, l.place_name, l.admin_area
                 FROM place_reading r
                 JOIN photo p ON p.id = r.photo_id
                 JOIN location l ON l.photo_id = r.photo_id
                 WHERE p.status = 'active'
                   AND p.vault_id IS NULL
                   AND l.place_source = 'photo'
                 ORDER BY r.photo_id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                let lat: Option<f64> = r.get(4)?;
                let lon: Option<f64> = r.get(5)?;
                Ok(StoredPlaceReading {
                    photo_id: PhotoId(r.get(0)?),
                    reading: PlaceReading {
                        town: r.get(1)?,
                        county: r.get(2)?,
                        state: r.get(3)?,
                    },
                    at: lat.zip(lon),
                    place_name: r.get(6)?,
                    admin_area: r.get(7)?,
                })
            })
            .map_err(Error::storage)?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(Error::storage)
    }
}
