//! SQLite implementation of [`DecodeStore`] — the files we could not read.

use rusqlite::{params, Row};
use tessera_core::{DecodeFailure, DecodeStore, Error, PhotoId, Result, Timestamp};

use crate::sqlite::SqliteStore;

fn map_failure(row: &Row) -> rusqlite::Result<DecodeFailure> {
    Ok(DecodeFailure {
        photo_id: PhotoId(row.get(0)?),
        decoder_version: row.get(1)?,
        reason: row.get(2)?,
        failed_at: Timestamp(row.get(3)?),
    })
}

impl DecodeStore for SqliteStore {
    fn record_decode_failure(
        &self,
        photo: PhotoId,
        decoder_version: i64,
        reason: &str,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO decode_failure
                 (photo_id, decoder_version, reason, failed_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![photo.0, decoder_version, reason, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn clear_stale_decode_failures(&self, decoder_version: i64) -> Result<u64> {
        let conn = self.lock();
        let cleared = conn
            .execute(
                "DELETE FROM decode_failure WHERE decoder_version < ?1",
                [decoder_version],
            )
            .map_err(Error::storage)?;
        Ok(cleared as u64)
    }

    fn unreadable_count(&self) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM decode_failure f
             JOIN photo p ON p.id = f.photo_id AND p.status = 'active'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn unreadable(&self, limit: usize) -> Result<Vec<DecodeFailure>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT f.photo_id, f.decoder_version, f.reason, f.failed_at
                 FROM decode_failure f
                 JOIN photo p ON p.id = f.photo_id AND p.status = 'active'
                 ORDER BY f.failed_at DESC, f.photo_id DESC LIMIT ?1",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], map_failure)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }
}
