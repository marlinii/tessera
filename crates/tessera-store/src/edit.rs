//! SQLite implementation of [`EditStore`] — the provenance of derived images.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{Derivation, EditStore, Error, PhotoId, Result, Timestamp};

use crate::sqlite::SqliteStore;

fn map_derivation(row: &Row) -> rusqlite::Result<Derivation> {
    Ok(Derivation {
        photo_id: PhotoId(row.get(0)?),
        source_id: PhotoId(row.get(1)?),
        ops_json: row.get(2)?,
        created_by: row.get(3)?,
        created_at: Timestamp(row.get(4)?),
        model: row.get(5)?,
        generated: row.get::<_, i64>(6)? != 0,
        credentialed: row.get::<_, i64>(7)? != 0,
    })
}

impl EditStore for SqliteStore {
    fn record_derivation(
        &self,
        photo: PhotoId,
        source: PhotoId,
        ops_json: &str,
        created_by: &str,
    ) -> Result<()> {
        if photo == source {
            return Err(Error::InvalidData(
                "a photo cannot be derived from itself".into(),
            ));
        }
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO derivation
                 (photo_id, source_id, ops_json, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![photo.0, source.0, ops_json, created_by, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn mark_made(
        &self,
        photo: PhotoId,
        model: Option<&str>,
        generated: bool,
        credentialed: bool,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE derivation SET model = ?2, generated = ?3, credentialed = ?4
             WHERE photo_id = ?1",
            params![photo.0, model, generated as i64, credentialed as i64],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn made_among(&self, photos: &[PhotoId]) -> Result<Vec<(PhotoId, bool)>> {
        if photos.is_empty() {
            return Ok(Vec::new());
        }
        // Ids are integers this process owns: formatted, not bound.
        let ids: Vec<String> = photos.iter().map(|p| p.0.to_string()).collect();
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT photo_id, generated FROM derivation WHERE photo_id IN ({})",
                ids.join(",")
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| Ok((PhotoId(r.get(0)?), r.get::<_, i64>(1)? != 0)))
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Error::storage)
    }

    fn derivation_of(&self, photo: PhotoId) -> Result<Option<Derivation>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT photo_id, source_id, ops_json, created_by, created_at,
                    model, generated, credentialed
             FROM derivation WHERE photo_id = ?1",
            [photo.0],
            map_derivation,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn derivatives_of(&self, source: PhotoId) -> Result<Vec<Derivation>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT photo_id, source_id, ops_json, created_by, created_at,
                    model, generated, credentialed
                 FROM derivation WHERE source_id = ?1 ORDER BY created_at, photo_id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([source.0], map_derivation)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }
}
