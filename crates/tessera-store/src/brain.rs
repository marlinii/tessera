//! SQLite implementation of [`BrainStore`] — the derived knowledge graph.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{
    BrainStore, Correction, Entity, EntityId, EntityKind, EntityTally, Error, Event, EventId,
    EventKind, PhotoId, Result, Rollup, RollupScope, Timestamp,
};

use crate::sqlite::SqliteStore;

fn map_entity(row: &Row) -> rusqlite::Result<(i64, String, String, Option<String>)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

/// `(id, kind, title, time_start, time_end, place, member_entities_json)`.
type RawEvent = (
    i64,
    String,
    String,
    i64,
    i64,
    Option<String>,
    Option<String>,
);

fn map_event(row: &Row) -> rusqlite::Result<RawEvent> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn raw_to_event(raw: RawEvent) -> Result<Event> {
    let (id, kind, title, start, end, place, members) = raw;
    let member_entities: Vec<EntityId> = match members {
        Some(json) => serde_json::from_str::<Vec<i64>>(&json)
            .map_err(|e| Error::InvalidData(format!("event members: {e}")))?
            .into_iter()
            .map(EntityId)
            .collect(),
        None => Vec::new(),
    };
    Ok(Event {
        id: EventId(id),
        kind: EventKind::parse(&kind)?,
        title,
        time_start: Timestamp(start),
        time_end: Timestamp(end),
        place,
        member_entities,
    })
}

fn map_rollup(row: &Row) -> rusqlite::Result<(String, String, String, String, i64)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

fn raw_to_rollup(raw: (String, String, String, String, i64)) -> Result<Rollup> {
    let (scope, scope_id, summary_text, stats_json, updated_at) = raw;
    Ok(Rollup {
        scope: RollupScope::parse(&scope)?,
        scope_id,
        summary_text,
        stats_json,
        updated_at: Timestamp(updated_at),
    })
}

fn map_correction(row: &Row) -> rusqlite::Result<Correction> {
    Ok(Correction {
        id: row.get(0)?,
        target: row.get(1)?,
        before_json: row.get(2)?,
        after_json: row.get(3)?,
        user: row.get(4)?,
        created_at: Timestamp(row.get(5)?),
    })
}

impl BrainStore for SqliteStore {
    fn clear_brain(&self) -> Result<()> {
        let conn = self.lock();
        // `entity_appearance` cascades from `entity`; `correction` is user
        // signal and survives rebuilds.
        conn.execute_batch(
            "DELETE FROM entity_appearance;
             DELETE FROM relationship;
             DELETE FROM entity;
             DELETE FROM event;
             DELETE FROM rollup;",
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn put_entity(&self, kind: EntityKind, label: &str) -> Result<EntityId> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO entity (kind, label) VALUES (?1, ?2)",
            params![kind.as_str(), label],
        )
        .map_err(Error::storage)?;
        Ok(EntityId(conn.last_insert_rowid()))
    }

    fn add_appearance(&self, entity: EntityId, photo: PhotoId, confidence: f32) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO entity_appearance (entity_id, photo_id, confidence)
             VALUES (?1, ?2, ?3)",
            params![entity.0, photo.0, confidence as f64],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn put_event(
        &self,
        kind: EventKind,
        title: &str,
        time_start: Timestamp,
        time_end: Timestamp,
        place: Option<&str>,
        member_entities: &[EntityId],
    ) -> Result<EventId> {
        let members =
            serde_json::to_string(&member_entities.iter().map(|e| e.0).collect::<Vec<_>>())
                .map_err(|e| Error::InvalidData(format!("event members: {e}")))?;
        let conn = self.lock();
        conn.execute(
            "INSERT INTO event (kind, title, time_start, time_end, place, member_entities_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                kind.as_str(),
                title,
                time_start.0,
                time_end.0,
                place,
                members
            ],
        )
        .map_err(Error::storage)?;
        Ok(EventId(conn.last_insert_rowid()))
    }

    fn put_rollup(
        &self,
        scope: RollupScope,
        scope_id: &str,
        summary: &str,
        stats: &str,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO rollup (scope, scope_id, summary_text, stats_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![scope.as_str(), scope_id, summary, stats, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn list_entities(&self, kind: Option<EntityKind>) -> Result<Vec<Entity>> {
        let conn = self.lock();
        let (sql, filter) = match kind {
            Some(k) => (
                "SELECT id, kind, label, contact_id FROM entity WHERE kind = ?1 ORDER BY label",
                Some(k.as_str()),
            ),
            None => (
                "SELECT id, kind, label, contact_id FROM entity ORDER BY label",
                None,
            ),
        };
        let mut stmt = conn.prepare(sql).map_err(Error::storage)?;
        let rows = match filter {
            Some(k) => stmt.query_map([k], map_entity),
            None => stmt.query_map([], map_entity),
        }
        .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, kind, label, contact_id) = r.map_err(Error::storage)?;
            out.push(Entity {
                id: EntityId(id),
                kind: EntityKind::parse(&kind)?,
                label,
                contact_id,
            });
        }
        Ok(out)
    }

    fn entity_photos(&self, entity: EntityId) -> Result<Vec<PhotoId>> {
        // Pass 4 indexes every photo, sealed or not — a vault the owner opens
        // should already know what is in it. What a thing's photos *are*, to
        // anyone asking, is only the ones that can be seen.
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT a.photo_id FROM entity_appearance a
                 JOIN photo p ON p.id = a.photo_id
                 WHERE a.entity_id = ?1 AND p.status = 'active' AND {visible}
                 ORDER BY p.taken_at DESC, p.id DESC"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([entity.0], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn entity_photo_counts(
        &self,
        kind: Option<EntityKind>,
        like: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntityTally>> {
        let visible = self.visible("p");
        let conn = self.lock();
        // `l.place_name` is a bare column beside a single MAX(): SQLite
        // answers it from the row that produced the maximum, so the place is
        // the one the latest photo knew rather than an arbitrary one.
        let mut sql = String::from(
            "SELECT e.id, e.kind, e.label, e.contact_id, COUNT(a.photo_id) AS photos,
                    MAX(COALESCE(p.taken_at, p.imported_at)) AS last_seen, l.place_name
             FROM entity e
             JOIN entity_appearance a ON a.entity_id = e.id
             JOIN photo p ON p.id = a.photo_id AND p.status = 'active'
             LEFT JOIN location l ON l.photo_id = p.id",
        );
        // An entity every photo of which is out of sight is not listed at
        // all: listing it would be a promise the library cannot keep.
        sql.push_str(&format!(" WHERE {visible}"));
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(k) = kind {
            args.push(Box::new(k.as_str().to_string()));
            sql.push_str(&format!(" AND e.kind = ?{}", args.len()));
        }
        if let Some(needle) = like {
            args.push(Box::new(format!("%{}%", needle.to_lowercase())));
            sql.push_str(&format!(" AND LOWER(e.label) LIKE ?{}", args.len()));
        }
        args.push(Box::new(limit as i64));
        sql.push_str(&format!(
            " GROUP BY e.id ORDER BY photos DESC, e.label ASC LIMIT ?{}",
            args.len()
        ));

        let mut stmt = conn.prepare(&sql).map_err(Error::storage)?;
        let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let rows = stmt
            .query_map(params.as_slice(), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind, label, contact_id, photos, last_seen, place) =
                row.map_err(Error::storage)?;
            out.push(EntityTally {
                entity: Entity {
                    id: EntityId(id),
                    kind: EntityKind::parse(&kind)?,
                    label,
                    contact_id,
                },
                photos: photos as u64,
                last_seen: last_seen.map(Timestamp),
                place,
            });
        }
        Ok(out)
    }

    fn photo_entities(&self, photo: PhotoId) -> Result<Vec<Entity>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT e.id, e.kind, e.label, e.contact_id
                 FROM entity_appearance a
                 JOIN entity e ON e.id = a.entity_id
                 WHERE a.photo_id = ?1
                 ORDER BY e.kind, e.label",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind, label, contact_id) = row.map_err(Error::storage)?;
            out.push(Entity {
                id: EntityId(id),
                kind: EntityKind::parse(&kind)?,
                label,
                contact_id,
            });
        }
        Ok(out)
    }

    fn list_events(&self) -> Result<Vec<Event>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, title, time_start, time_end, place, member_entities_json
                 FROM event ORDER BY time_start DESC",
            )
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], map_event).map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(raw_to_event(r.map_err(Error::storage)?)?);
        }
        Ok(out)
    }

    fn get_event(&self, event: EventId) -> Result<Option<Event>> {
        let conn = self.lock();
        let raw = conn
            .query_row(
                "SELECT id, kind, title, time_start, time_end, place, member_entities_json
                 FROM event WHERE id = ?1",
                [event.0],
                map_event,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(raw_to_event).transpose()
    }

    fn get_rollup(&self, scope: RollupScope, scope_id: &str) -> Result<Option<Rollup>> {
        let conn = self.lock();
        let raw = conn
            .query_row(
                "SELECT scope, scope_id, summary_text, stats_json, updated_at
                 FROM rollup WHERE scope = ?1 AND scope_id = ?2",
                params![scope.as_str(), scope_id],
                map_rollup,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(raw_to_rollup).transpose()
    }

    fn list_rollups(&self, scope: RollupScope) -> Result<Vec<Rollup>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT scope, scope_id, summary_text, stats_json, updated_at
                 FROM rollup WHERE scope = ?1 ORDER BY scope_id DESC",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([scope.as_str()], map_rollup)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(raw_to_rollup(r.map_err(Error::storage)?)?);
        }
        Ok(out)
    }
    fn record_correction(
        &self,
        target: &str,
        before_json: Option<&str>,
        after_json: Option<&str>,
        user: Option<&str>,
    ) -> Result<i64> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO correction (target, before_json, after_json, user, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![target, before_json, after_json, user, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(conn.last_insert_rowid())
    }

    fn corrections_for(&self, prefix: &str) -> Result<Vec<Correction>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, target, before_json, after_json, user, created_at
                 FROM correction
                 WHERE target >= ?1 AND target < ?1 || X'FF'
                 ORDER BY created_at, id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([prefix], map_correction)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn delete_correction(&self, id: i64) -> Result<bool> {
        let conn = self.lock();
        let gone = conn
            .execute("DELETE FROM correction WHERE id = ?1", [id])
            .map_err(Error::storage)?;
        Ok(gone > 0)
    }

    fn list_corrections(&self, limit: usize) -> Result<Vec<Correction>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, target, before_json, after_json, user, created_at
                 FROM correction ORDER BY created_at DESC, id DESC LIMIT ?1",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], map_correction)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }
}
