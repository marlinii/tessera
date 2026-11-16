//! SQLite implementation of [`AiBrainStore`] — the brains the owner added,
//! what each does, and every photo sent off this computer.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{
    AiBrain, AiBrainStore, Assignment, Capability, Error, Locality, NewAiBrain, PhotoId, Reach,
    Result, SendTally, Sent, ServiceApi, Timestamp,
};

use crate::sqlite::SqliteStore;

const BRAIN_COLS: &str =
    "id, name, family, api, endpoint, model, key_id, locality, destination, created_at";

fn brain(r: &Row<'_>) -> rusqlite::Result<(AiBrain, Option<String>, String)> {
    Ok((
        AiBrain {
            id: r.get(0)?,
            name: r.get(1)?,
            family: r.get(2)?,
            api: None,
            endpoint: r.get(4)?,
            model: r.get(5)?,
            key_id: r.get(6)?,
            locality: Locality::ThisComputer,
            destination: r.get(8)?,
            created_at: Timestamp(r.get(9)?),
        },
        r.get(3)?,
        r.get(7)?,
    ))
}

fn finish((mut b, api, locality): (AiBrain, Option<String>, String)) -> Result<AiBrain> {
    b.api = api.as_deref().map(ServiceApi::parse).transpose()?;
    b.locality = Locality::parse(&locality)?;
    Ok(b)
}

impl AiBrainStore for SqliteStore {
    fn add_brain(&self, new: &NewAiBrain) -> Result<i64> {
        if new.family.is_some() == new.api.is_some() {
            return Err(Error::InvalidData(
                "a brain is either a local model or a service".into(),
            ));
        }
        // A local model is on this computer by definition; a service is
        // wherever it was found to be, and somewhere else until it was.
        let locality = match (&new.family, new.locality) {
            (Some(_), _) => Locality::ThisComputer,
            (None, Some(l)) => l,
            (None, None) => Locality::Internet,
        };
        let conn = self.lock();
        conn.execute(
            "INSERT INTO ai_brain
                 (name, family, api, endpoint, model, key_id, locality, destination, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                new.name,
                new.family,
                new.api.map(ServiceApi::as_str),
                new.endpoint,
                new.model,
                new.key_id,
                locality.as_str(),
                new.destination,
                Timestamp::now().0
            ],
        )
        .map_err(Error::storage)?;
        Ok(conn.last_insert_rowid())
    }

    fn list_brains(&self) -> Result<Vec<AiBrain>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!("SELECT {BRAIN_COLS} FROM ai_brain ORDER BY id"))
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], brain).map_err(Error::storage)?;
        rows.map(|r| finish(r.map_err(Error::storage)?)).collect()
    }

    fn get_brain(&self, id: i64) -> Result<Option<AiBrain>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {BRAIN_COLS} FROM ai_brain WHERE id = ?1"),
            [id],
            brain,
        )
        .optional()
        .map_err(Error::storage)?
        .map(finish)
        .transpose()
    }

    fn remove_brain(&self, id: i64) -> Result<bool> {
        let conn = self.lock();
        // Assignments go with it (ON DELETE CASCADE); the send record stays.
        let n = conn
            .execute("DELETE FROM ai_brain WHERE id = ?1", [id])
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn assign(&self, a: &Assignment) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO ai_assignment
                 (capability, brain_id, sensitive, vaulted, warned_at, warning_version, assigned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                a.capability.as_str(),
                a.brain,
                a.reach.sensitive as i64,
                a.reach.vaulted as i64,
                a.warned_at.map(|t| t.0),
                a.warning_version,
                a.assigned_at.0
            ],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn unassign(&self, capability: Capability) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "DELETE FROM ai_assignment WHERE capability = ?1",
                [capability.as_str()],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn assignments(&self) -> Result<Vec<Assignment>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT capability, brain_id, sensitive, vaulted, warned_at, warning_version,
                        assigned_at
                 FROM ai_assignment ORDER BY capability",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (cap, brain, sensitive, vaulted, warned, version, at) =
                row.map_err(Error::storage)?;
            out.push(Assignment {
                capability: Capability::parse(&cap)?,
                brain,
                reach: Reach { sensitive, vaulted },
                warned_at: warned.map(Timestamp),
                warning_version: version,
                assigned_at: Timestamp(at),
            });
        }
        Ok(out)
    }

    fn record_sends(
        &self,
        brain: &AiBrain,
        capability: Capability,
        photos: &[PhotoId],
    ) -> Result<()> {
        if photos.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let at = Timestamp::now().0;
        for photo in photos {
            tx.execute(
                "INSERT INTO ai_send (at, brain_name, destination, capability, photo_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    at,
                    brain.name,
                    brain.destination,
                    capability.as_str(),
                    photo.0
                ],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }

    fn send_tallies(&self) -> Result<Vec<SendTally>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT brain_name, destination, capability, COUNT(DISTINCT photo_id), MAX(at)
                 FROM ai_send
                 GROUP BY brain_name, destination, capability
                 ORDER BY MAX(at) DESC",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (brain, destination, cap, photos, last) = row.map_err(Error::storage)?;
            out.push(SendTally {
                brain,
                destination,
                capability: Capability::parse(&cap)?,
                photos: photos as u64,
                last: Timestamp(last),
            });
        }
        Ok(out)
    }

    fn sends_of(&self, photo: PhotoId) -> Result<Vec<Sent>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT brain_name, destination, capability, at FROM ai_send
                 WHERE photo_id = ?1 ORDER BY at DESC, id DESC",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (brain, destination, cap, at) = row.map_err(Error::storage)?;
            out.push(Sent {
                brain,
                destination,
                capability: Capability::parse(&cap)?,
                at: Timestamp(at),
            });
        }
        Ok(out)
    }
}
