//! SQLite implementation of [`VectorStore`] — brute-force cosine search over f32
//! blobs. Fine at personal scale; a sqlite-vec index can replace it behind the
//! same trait later.

use rusqlite::{params, OptionalExtension};
use tessera_core::{Error, PhotoId, Result, VectorHit, VectorStore};

use crate::sqlite::SqliteStore;

pub(crate) fn vec_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(v.len() * 4);
    for f in v {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

pub(crate) fn bytes_to_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

impl VectorStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_without_embedding(&self, model: &str) -> Result<u64> {
        // A vector from words is made by the search brain, which may be off
        // this computer and then is given only what the owner ticked.
        let reach = if model.starts_with("text:") {
            self.reach_sql("p", tessera_core::Capability::Search)
        } else {
            "1".to_string()
        };
        let conn = self.lock();
        conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active' AND {reach}
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM embedding e WHERE e.photo_id = p.id AND e.model = ?1
               )"
            ),
            [model],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_embedding(&self, photo: PhotoId, model: &str, vector: &[f32]) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO embedding (photo_id, model, dim, vec) VALUES (?1, ?2, ?3, ?4)",
            params![photo.0, model, vector.len() as i64, vec_to_bytes(vector)],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn has_embedding(&self, photo: PhotoId, model: &str) -> Result<bool> {
        let conn = self.lock();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM embedding WHERE photo_id = ?1 AND model = ?2",
                params![photo.0, model],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(found.is_some())
    }

    fn photos_without_embedding(&self, model: &str, limit: usize) -> Result<Vec<PhotoId>> {
        // A vector from words is made by the search brain, which may be off
        // this computer and then is given only what the owner ticked.
        let reach = if model.starts_with("text:") {
            self.reach_sql("p", tessera_core::Capability::Search)
        } else {
            "1".to_string()
        };
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT p.id FROM photo p
                 WHERE p.status = 'active' AND {reach}
                   -- A file this build cannot decode is not work, it is a
                   -- fact: leaving it in the queue means retrying it forever.
                   AND NOT EXISTS (
                       SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM embedding e WHERE e.photo_id = p.id AND e.model = ?1
                   )
                 ORDER BY p.id LIMIT ?2"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![model, limit as i64], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn nearest(&self, model: &str, query: &[f32], k: usize) -> Result<Vec<VectorHit>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT photo_id, vec FROM embedding WHERE model = ?1")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![model], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(Error::storage)?;

        let mut hits: Vec<VectorHit> = Vec::new();
        for r in rows {
            let (photo_id, bytes) = r.map_err(Error::storage)?;
            hits.push(VectorHit {
                photo_id: PhotoId(photo_id),
                score: cosine(query, &bytes_to_vec(&bytes)),
            });
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(k);
        Ok(hits)
    }

    fn get_embedding(&self, photo: PhotoId, model: &str) -> Result<Option<Vec<f32>>> {
        let conn = self.lock();
        let bytes: Option<Vec<u8>> = conn
            .query_row(
                "SELECT vec FROM embedding WHERE photo_id = ?1 AND model = ?2",
                params![photo.0, model],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(bytes.map(|b| bytes_to_vec(&b)))
    }

    fn embedding_models(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT model FROM embedding GROUP BY model ORDER BY COUNT(*) DESC, model")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn embedding_count(&self, model: &str) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM embedding WHERE model = ?1",
                params![model],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}
