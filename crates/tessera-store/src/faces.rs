//! SQLite implementation of [`FaceStore`] — opt-in, local-only face rows,
//! anonymous clusters, and person labels (Design Law 7).

use rusqlite::params;
use std::collections::HashMap;

use tessera_core::{
    CirclePerson, CircleTie, Circles, Error, Face, FaceCluster, FaceConsent, FaceEmbedding, FaceId,
    FaceStore, FacesForgotten, Merged, NamedPerson, NewFace, PhotoId, Result, Timestamp, YearCount,
};

use crate::sqlite::SqliteStore;
use crate::vectors::{bytes_to_vec, vec_to_bytes};

/// A `face` row: id, photo_id, bbox, cluster_id, confirmed.
fn face_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Face> {
    Ok(Face {
        id: FaceId(r.get(0)?),
        photo_id: PhotoId(r.get(1)?),
        bbox: r.get(2)?,
        cluster_id: r.get(3)?,
        confirmed: r.get::<_, i64>(4)? != 0,
    })
}

const CONSENT_VERSION: &str = "faces_consent_version";
const CONSENT_AT: &str = "faces_consent_at";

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
                "SELECT id, photo_id, bbox, cluster_id, confirmed FROM face
                 WHERE photo_id = ?1 ORDER BY id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], face_row)
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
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
            .prepare(&format!(
                "SELECT DISTINCT p.id FROM face f
                     JOIN photo p ON p.id = f.photo_id
                     WHERE f.cluster_id = ?1 AND {visible}
                     ORDER BY p.taken_at DESC, p.id DESC"
            ))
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

    fn circles(&self, limit: usize, min_photos: u64) -> Result<Circles> {
        let visible = self.visible("ph");
        // Photos per person per capture year; an undated photo counts toward
        // the total and no year.
        let per_year: Vec<(i64, Option<String>, Option<i32>, i64)> = {
            let conn = self.lock();
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT f.cluster_id, p.display_name,
                            CAST(strftime('%Y', ph.taken_at / 1000, 'unixepoch') AS INTEGER),
                            COUNT(DISTINCT ph.id)
                     FROM face f
                     JOIN photo ph ON ph.id = f.photo_id
                     LEFT JOIN person p ON p.cluster_id = f.cluster_id
                     WHERE f.cluster_id IS NOT NULL
                       AND ph.status = 'active' AND {visible}
                     GROUP BY 1, 3"
                ))
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .map_err(Error::storage)?;
            rows.collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };

        let mut people: HashMap<i64, CirclePerson> = HashMap::new();
        for (cluster, name, year, n) in per_year {
            let person = people.entry(cluster).or_insert_with(|| CirclePerson {
                cluster_id: cluster,
                display_name: name,
                photos: 0,
                years: Vec::new(),
            });
            person.photos += n as u64;
            if let Some(year) = year {
                person.years.push(YearCount {
                    year,
                    photos: n as u64,
                });
            }
        }
        let mut people: Vec<CirclePerson> = people
            .into_values()
            .filter(|p| p.photos >= min_photos.max(1))
            .collect();
        people.sort_by_key(|p| (std::cmp::Reverse(p.photos), p.cluster_id));
        people.truncate(limit);
        for p in &mut people {
            p.years.sort_by_key(|y| y.year);
        }
        if people.len() < 2 {
            return Ok(Circles {
                people,
                ties: Vec::new(),
            });
        }

        // Shared photos per pair per year, among the people kept. The ids
        // are clusters this store numbered, so the list is formatted in.
        let ids: Vec<String> = people.iter().map(|p| p.cluster_id.to_string()).collect();
        let ids = ids.join(",");
        let per_pair: Vec<(i64, i64, Option<i32>, i64)> = {
            let conn = self.lock();
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT f1.cluster_id, f2.cluster_id,
                            CAST(strftime('%Y', ph.taken_at / 1000, 'unixepoch') AS INTEGER),
                            COUNT(DISTINCT ph.id)
                     FROM face f1
                     JOIN face f2 ON f2.photo_id = f1.photo_id
                                 AND f2.cluster_id > f1.cluster_id
                     JOIN photo ph ON ph.id = f1.photo_id
                     WHERE f1.cluster_id IN ({ids}) AND f2.cluster_id IN ({ids})
                       AND ph.status = 'active' AND {visible}
                     GROUP BY 1, 2, 3"
                ))
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .map_err(Error::storage)?;
            rows.collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };
        let mut ties: HashMap<(i64, i64), CircleTie> = HashMap::new();
        for (a, b, year, n) in per_pair {
            let tie = ties.entry((a, b)).or_insert_with(|| CircleTie {
                a,
                b,
                photos: 0,
                years: Vec::new(),
            });
            tie.photos += n as u64;
            if let Some(year) = year {
                tie.years.push(YearCount {
                    year,
                    photos: n as u64,
                });
            }
        }
        let mut ties: Vec<CircleTie> = ties.into_values().collect();
        ties.sort_by_key(|t| (std::cmp::Reverse(t.photos), t.a, t.b));
        for t in &mut ties {
            t.years.sort_by_key(|y| y.year);
        }
        Ok(Circles { people, ties })
    }

    fn photos_together(&self, a: i64, b: i64) -> Result<Vec<PhotoId>> {
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT DISTINCT p.id FROM face f1
                     JOIN face f2 ON f2.photo_id = f1.photo_id AND f2.cluster_id = ?2
                     JOIN photo p ON p.id = f1.photo_id
                     WHERE f1.cluster_id = ?1 AND p.status = 'active' AND {visible}
                     ORDER BY p.taken_at DESC, p.id DESC"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![a, b], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        rows.map(|r| r.map(PhotoId))
            .collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }

    fn name_person(&self, cluster: i64, name: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "INSERT OR REPLACE INTO person (cluster_id, display_name) VALUES (?1, ?2)",
            params![cluster, name],
        )
        .map_err(Error::storage)?;
        // A key the first time it is named, kept from then on.
        tx.execute(
            "INSERT INTO person_key (key, cluster_id)
             SELECT lower(hex(randomblob(16))), ?1
             WHERE NOT EXISTS (SELECT 1 FROM person_key WHERE cluster_id = ?1)",
            [cluster],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn person_named(&self, name: &str, except: i64) -> Result<Option<i64>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        conn.query_row(
            "SELECT cluster_id FROM person
             WHERE trim(display_name) = trim(?1) COLLATE NOCASE AND cluster_id != ?2
               AND EXISTS (SELECT 1 FROM face f WHERE f.cluster_id = person.cluster_id)
             ORDER BY cluster_id LIMIT 1",
            params![name, except],
            |r| r.get(0),
        )
        .optional()
        .map_err(Error::storage)
    }

    fn merge_people(&self, from: i64, into: i64) -> Result<Merged> {
        if from == into {
            return Ok(Merged::default());
        }
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let faces: Vec<i64> = {
            let mut stmt = tx
                .prepare("SELECT id FROM face WHERE cluster_id = ?1 ORDER BY id")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([from], |r| r.get(0))
                .map_err(Error::storage)?;
            rows.collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };
        let keys: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT key FROM person_key WHERE cluster_id = ?1 ORDER BY rowid")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([from], |r| r.get(0))
                .map_err(Error::storage)?;
            rows.collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };
        tx.execute(
            "UPDATE face SET cluster_id = ?2 WHERE cluster_id = ?1",
            params![from, into],
        )
        .map_err(Error::storage)?;
        tx.execute(
            "UPDATE person_key SET cluster_id = ?2 WHERE cluster_id = ?1",
            params![from, into],
        )
        .map_err(Error::storage)?;
        tx.execute("DELETE FROM person WHERE cluster_id = ?1", [from])
            .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(Merged { faces, keys })
    }

    fn unmerge_people(&self, merged: &Merged, from_cluster: i64, to: i64) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for face in &merged.faces {
            tx.execute(
                "UPDATE face SET cluster_id = ?3 WHERE id = ?1 AND cluster_id = ?2",
                params![face, from_cluster, to],
            )
            .map_err(Error::storage)?;
        }
        for key in &merged.keys {
            tx.execute(
                "UPDATE person_key SET cluster_id = ?3 WHERE key = ?1 AND cluster_id = ?2",
                params![key, from_cluster, to],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn person_faces(&self, cluster: i64) -> Result<Vec<Face>> {
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT f.id, f.photo_id, f.bbox, f.cluster_id, f.confirmed
                 FROM face f JOIN photo p ON p.id = f.photo_id
                 WHERE f.cluster_id = ?1 AND p.status = 'active' AND {visible}
                 ORDER BY f.confirmed, p.taken_at DESC, f.id"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([cluster], face_row)
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }

    fn get_face(&self, face: FaceId) -> Result<Option<Face>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        conn.query_row(
            "SELECT id, photo_id, bbox, cluster_id, confirmed FROM face WHERE id = ?1",
            [face.0],
            face_row,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn confirm_faces(&self, cluster: i64, faces: Option<&[FaceId]>) -> Result<Vec<FaceId>> {
        let candidates: Vec<FaceId> = self
            .person_faces(cluster)?
            .into_iter()
            .filter(|f| !f.confirmed)
            .filter(|f| faces.map_or(true, |ids| ids.contains(&f.id)))
            .map(|f| f.id)
            .collect();
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for f in &candidates {
            tx.execute(
                "UPDATE face SET confirmed = 1 WHERE id = ?1 AND cluster_id = ?2",
                params![f.0, cluster],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(candidates)
    }

    fn unconfirm_faces(&self, faces: &[FaceId]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for f in faces {
            tx.execute("UPDATE face SET confirmed = 0 WHERE id = ?1", [f.0])
                .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn move_face(&self, face: FaceId, to: Option<i64>, confirmed: bool) -> Result<i64> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let cluster = match to {
            Some(c) => c,
            None => tx
                .query_row(
                    "SELECT COALESCE(MAX(cluster_id), 0) + 1 FROM face",
                    [],
                    |r| r.get(0),
                )
                .map_err(Error::storage)?,
        };
        let changed = tx
            .execute(
                "UPDATE face SET cluster_id = ?2, confirmed = ?3 WHERE id = ?1",
                params![face.0, cluster, confirmed],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("face", face.0));
        }
        tx.commit().map_err(Error::storage)?;
        Ok(cluster)
    }

    fn named_people(&self) -> Result<Vec<NamedPerson>> {
        let visible = self.visible("ph");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT (SELECT k.key FROM person_key k WHERE k.cluster_id = pe.cluster_id
                          ORDER BY k.rowid LIMIT 1),
                        pe.cluster_id, pe.display_name,
                        COUNT(DISTINCT ph.id),
                        COUNT(DISTINCT CASE WHEN f.confirmed = 1 THEN ph.id END)
                 FROM person pe
                 JOIN face f ON f.cluster_id = pe.cluster_id
                 JOIN photo ph ON ph.id = f.photo_id AND ph.status = 'active' AND {visible}
                 GROUP BY pe.cluster_id
                 ORDER BY 4 DESC, pe.display_name"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (key, cluster_id, name, photos, confirmed) = r.map_err(Error::storage)?;
            // Every named cluster has a key; one without would be a bug, and
            // is left out rather than offered unshareable.
            if let Some(key) = key {
                out.push(NamedPerson {
                    key,
                    cluster_id,
                    name,
                    photos: photos as u64,
                    confirmed: confirmed as u64,
                });
            }
        }
        Ok(out)
    }

    fn unname_person(&self, cluster: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM person WHERE cluster_id = ?1", [cluster])
            .map_err(Error::storage)?;
        Ok(())
    }

    fn face_consent(&self) -> Result<Option<FaceConsent>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        let get = |key: &str| -> Result<Option<String>> {
            conn.query_row(
                "SELECT value FROM library_meta WHERE key = ?1",
                [key],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(Error::storage)
        };
        let (Some(version), Some(at)) = (get(CONSENT_VERSION)?, get(CONSENT_AT)?) else {
            return Ok(None);
        };
        Ok(Some(FaceConsent {
            version,
            at: Timestamp(at.parse().unwrap_or(0)),
        }))
    }

    fn record_face_consent(&self, version: &str) -> Result<FaceConsent> {
        let at = Timestamp::now();
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for (key, value) in [
            (CONSENT_VERSION, version.to_string()),
            (CONSENT_AT, at.0.to_string()),
        ] {
            tx.execute(
                "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(FaceConsent {
            version: version.to_string(),
            at,
        })
    }

    fn forget_faces(&self) -> Result<FacesForgotten> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let faces = tx.execute("DELETE FROM face", []).map_err(Error::storage)? as u64;
        let names = tx
            .execute("DELETE FROM person", [])
            .map_err(Error::storage)? as u64;
        for statement in [
            "DELETE FROM face_scan",
            // Every key goes: a share that named someone now fails closed.
            "DELETE FROM person_key",
            "DELETE FROM correction WHERE target LIKE 'person:%'",
            "DELETE FROM correction WHERE target LIKE 'faces:%'",
            "DELETE FROM correction WHERE target LIKE 'face:%'",
        ] {
            tx.execute(statement, []).map_err(Error::storage)?;
        }
        for key in [CONSENT_VERSION, CONSENT_AT, "provider:faces"] {
            tx.execute("DELETE FROM library_meta WHERE key = ?1", [key])
                .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(FacesForgotten { faces, names })
    }

    fn face_count(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM face", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}
