//! SQLite implementation of [`FaceStore`] — opt-in, local-only face rows,
//! anonymous clusters, and person labels (Design Law 7).

use rusqlite::params;
use tessera_core::{
    Error, Face, FaceCluster, FaceEmbedding, FaceId, FaceStore, NewFace, PhotoId, Result, Timestamp,
};

use crate::sqlite::SqliteStore;
use crate::vectors::{bytes_to_vec, vec_to_bytes};

impl FaceStore for SqliteStore {
    /// The same question as the query above, asked for a number. The
    /// interface polls this while a library enriches; building the list of
    /// ids to measure its length is work nobody reads.
    fn count_photos_needing_faces(&self, pass_version: i64) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM photo p
             WHERE p.status = 'active' AND p.vault_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id)
               AND NOT EXISTS (
                   SELECT 1 FROM face_scan s
                   WHERE s.photo_id = p.id AND s.pass_version >= ?1
               )",
            [pass_version],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_faces(&self, photo: PhotoId, pass_version: i64, faces: &[NewFace]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute("DELETE FROM face WHERE photo_id = ?1", [photo.0])
            .map_err(Error::storage)?;
        for face in faces {
            tx.execute(
                "INSERT INTO face (photo_id, bbox, embedding, cluster_id)
                 VALUES (?1, ?2, ?3, NULL)",
                params![photo.0, face.bbox, vec_to_bytes(&face.embedding)],
            )
            .map_err(Error::storage)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO face_scan (photo_id, pass_version, scanned_at)
             VALUES (?1, ?2, ?3)",
            params![photo.0, pass_version, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn faces_for(&self, photo: PhotoId) -> Result<Vec<Face>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, bbox, cluster_id FROM face
                 WHERE photo_id = ?1 ORDER BY id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, bbox, cluster_id) = r.map_err(Error::storage)?;
            out.push(Face {
                id: FaceId(id),
                photo_id: photo,
                bbox,
                cluster_id,
            });
        }
        Ok(out)
    }

    fn photos_needing_faces(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        // A photo in a vault never enters the face layer, whether or not
        // that vault is open (Design Law 6 and 7): clusters are cross-photo,
        // so a face embedded while a vault was unlocked would still be in its
        // cluster after it was sealed — membership outliving the lock.
        let mut stmt = conn
            .prepare(
                "SELECT p.id FROM photo p
                 WHERE p.status = 'active' AND p.vault_id IS NULL
                   -- A file this build cannot decode is not work, it is a
                   -- fact: leaving it in the queue means retrying it forever.
                   AND NOT EXISTS (
                       SELECT 1 FROM decode_failure f WHERE f.photo_id = p.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM face_scan s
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

    fn all_face_embeddings(&self) -> Result<Vec<FaceEmbedding>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT id, embedding, cluster_id FROM face ORDER BY id")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, bytes, cluster_id) = r.map_err(Error::storage)?;
            out.push(FaceEmbedding {
                id: FaceId(id),
                embedding: bytes_to_vec(&bytes),
                cluster_id,
            });
        }
        Ok(out)
    }

    fn assign_cluster(&self, face: FaceId, cluster: i64) -> Result<()> {
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE face SET cluster_id = ?2 WHERE id = ?1",
                params![face.0, cluster],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("face", face.0));
        }
        Ok(())
    }

    fn list_people(&self) -> Result<Vec<FaceCluster>> {
        let visible = self.visible("ph");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT f.cluster_id, p.display_name, COUNT(*),
                        COUNT(DISTINCT ph.id)
                 FROM face f
                 JOIN photo ph ON ph.id = f.photo_id AND {visible}
                 LEFT JOIN person p ON p.cluster_id = f.cluster_id
                 WHERE f.cluster_id IS NOT NULL
                 GROUP BY f.cluster_id
                 ORDER BY COUNT(*) DESC, f.cluster_id"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(FaceCluster {
                    cluster_id: r.get(0)?,
                    display_name: r.get(1)?,
                    faces: r.get::<_, i64>(2)? as u64,
                    photos: r.get::<_, i64>(3)? as u64,
                })
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn person_photos(&self, cluster: i64) -> Result<Vec<PhotoId>> {
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                &format!(
                    "SELECT DISTINCT p.id FROM face f
                     JOIN photo p ON p.id = f.photo_id
                     WHERE f.cluster_id = ?1 AND {visible}
                     ORDER BY p.taken_at DESC, p.id DESC"
                ),
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([cluster], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn name_person(&self, cluster: i64, name: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO person (cluster_id, display_name) VALUES (?1, ?2)",
            params![cluster, name],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn unname_person(&self, cluster: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM person WHERE cluster_id = ?1", [cluster])
            .map_err(Error::storage)?;
        Ok(())
    }

    fn face_count(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM face", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}
