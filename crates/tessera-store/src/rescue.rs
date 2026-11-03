//! SQLite implementation of [`RescueStore`] — the photographs inside
//! screenshots, and what the owner made of them (spec §10.4).

use rusqlite::{params, OptionalExtension};
use tessera_core::{Error, PhotoId, Rescuable, Rescue, RescueStore, Result, Timestamp};

use crate::sqlite::SqliteStore;

/// Screenshots holding a photograph, still to be decided.
const OFFERED: &str = "FROM appearance a JOIN photo p ON p.id = a.photo_id
     WHERE a.kind = 'screenshot' AND a.photo_within IS NOT NULL
       AND p.status = 'active' AND p.vault_id IS NULL
       AND NOT EXISTS (SELECT 1 FROM rescue r WHERE r.screenshot_id = p.id)";

fn parse(json: &str) -> Option<[f32; 4]> {
    let v: Vec<f32> = serde_json::from_str(json).ok()?;
    v.try_into().ok()
}

impl RescueStore for SqliteStore {
    fn put_photo_within(&self, screenshot: PhotoId, within: [f32; 4]) -> Result<()> {
        let json = serde_json::to_string(&within.map(|v| (v * 10_000.0).round() / 10_000.0))
            .map_err(|e| Error::InvalidData(e.to_string()))?;
        let conn = self.lock();
        conn.execute(
            "UPDATE appearance SET photo_within = ?2 WHERE photo_id = ?1",
            params![screenshot.0, json],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn photo_within(&self, screenshot: PhotoId) -> Result<Option<[f32; 4]>> {
        let conn = self.lock();
        let json: Option<String> = conn
            .query_row(
                "SELECT photo_within FROM appearance WHERE photo_id = ?1",
                [screenshot.0],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)?
            .flatten();
        Ok(json.as_deref().and_then(parse))
    }

    fn rescuable(&self, limit: usize) -> Result<Vec<Rescuable>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT p.id, a.photo_within, p.taken_at {OFFERED}
                 ORDER BY COALESCE(p.taken_at, p.imported_at) DESC, p.id DESC LIMIT ?1"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, within, taken) = row.map_err(Error::storage)?;
            if let Some(within) = parse(&within) {
                out.push(Rescuable {
                    screenshot: PhotoId(id),
                    within,
                    taken_at: taken.map(Timestamp),
                });
            }
        }
        Ok(out)
    }

    fn count_rescuable(&self) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(&format!("SELECT COUNT(*) {OFFERED}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn rescue_of(&self, screenshot: PhotoId) -> Result<Option<Rescue>> {
        let conn = self.lock();
        let row: Option<(Option<i64>, bool)> = conn
            .query_row(
                "SELECT photo_id, dismissed FROM rescue WHERE screenshot_id = ?1",
                [screenshot.0],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(match row {
            None => None,
            Some((_, true)) => Some(Rescue::Dismissed),
            Some((Some(photo), false)) => Some(Rescue::Rescued(PhotoId(photo))),
            // Rescued, and what was kept since deleted: decided all the same.
            Some((None, false)) => Some(Rescue::Dismissed),
        })
    }

    fn record_rescue(&self, screenshot: PhotoId, rescue: Rescue) -> Result<()> {
        let (photo, dismissed) = match rescue {
            Rescue::Rescued(p) => (Some(p.0), false),
            Rescue::Dismissed => (None, true),
        };
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO rescue (screenshot_id, photo_id, dismissed, at)
             VALUES (?1, ?2, ?3, ?4)",
            params![screenshot.0, photo, dismissed, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_rescue(&self, screenshot: PhotoId) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "DELETE FROM rescue WHERE screenshot_id = ?1",
                [screenshot.0],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn rescued_from(&self, photo: PhotoId) -> Result<Option<PhotoId>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT screenshot_id FROM rescue WHERE photo_id = ?1",
            [photo.0],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map(|v| v.map(PhotoId))
        .map_err(Error::storage)
    }
}
