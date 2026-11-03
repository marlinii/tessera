//! SQLite implementation of [`SuggestStore`] — what surfacing reads beyond
//! the face layer and the brain (spec §10.4).

use std::collections::HashSet;

use rusqlite::params_from_iter;
use tessera_core::{AlbumId, Error, PhotoId, Result, SuggestStore, Timestamp};

use crate::sqlite::SqliteStore;

/// `?, ?, …` for `n` values.
fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

impl SuggestStore for SqliteStore {
    fn unopened_before(
        &self,
        photos: &[PhotoId],
        before: Timestamp,
    ) -> Result<Vec<(PhotoId, Timestamp)>> {
        let mut out = Vec::new();
        let conn = self.lock();
        for chunk in photos.chunks(500) {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT p.id, p.taken_at FROM photo p
                     WHERE p.id IN ({})
                       AND p.status = 'active' AND p.vault_id IS NULL
                       AND p.sensitivity_tier NOT IN ('sensitive', 'vaulted')
                       -- `+`: by id, through the list, never by walking the
                       -- capture-time index from the start of the library.
                       AND +p.taken_at IS NOT NULL AND +p.taken_at < ?
                       AND NOT EXISTS (SELECT 1 FROM photo_view v WHERE v.photo_id = p.id)",
                    marks(chunk.len())
                ))
                .map_err(Error::storage)?;
            let args = chunk.iter().map(|p| p.0).chain(std::iter::once(before.0));
            let rows = stmt
                .query_map(params_from_iter(args), |r| {
                    Ok((PhotoId(r.get(0)?), Timestamp(r.get(1)?)))
                })
                .map_err(Error::storage)?;
            for r in rows {
                out.push(r.map_err(Error::storage)?);
            }
        }
        out.sort_by_key(|(p, t)| (t.0, p.0));
        Ok(out)
    }

    fn taken_between(&self, from: Timestamp, to: Timestamp) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                // Through the capture-time index: `+` keeps the planner off
                // the status and vault indexes, which would walk the whole
                // library for each occasion (3 ms a time at fifty thousand).
                "SELECT id FROM photo
                 WHERE taken_at BETWEEN ?1 AND ?2 AND +status = 'active' AND +vault_id IS NULL
                 ORDER BY taken_at, id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([from.0, to.0], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        rows.map(|r| r.map(PhotoId))
            .collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }

    fn in_albums(&self, photos: &[PhotoId]) -> Result<HashSet<PhotoId>> {
        let mut out = HashSet::new();
        let conn = self.lock();
        for chunk in photos.chunks(500) {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT DISTINCT ap.photo_id FROM album_photo ap
                     JOIN album a ON a.id = ap.album_id AND a.kind = 'manual'
                     WHERE ap.photo_id IN ({})",
                    marks(chunk.len())
                ))
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map(params_from_iter(chunk.iter().map(|p| p.0)), |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(Error::storage)?;
            for r in rows {
                out.insert(PhotoId(r.map_err(Error::storage)?));
            }
        }
        Ok(out)
    }

    fn delete_album_if_empty(&self, album: AlbumId) -> Result<bool> {
        let conn = self.lock();
        // Kept while anything holds it: a photo, a space, a share landing
        // in it or naming it in its scope.
        let n = conn
            .execute(
                "DELETE FROM album WHERE id = ?1
                   AND NOT EXISTS (SELECT 1 FROM album_photo WHERE album_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM space WHERE album_id = ?1)
                   AND NOT EXISTS (SELECT 1 FROM share WHERE landing_album = ?1
                                     OR scope LIKE '%\"album\":' || ?1 || '}%'
                                     OR scope LIKE '%\"album\":' || ?1 || ',%')",
                [album.0],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }
}
