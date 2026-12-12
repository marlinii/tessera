//! SQLite implementation of [`FaceStore`]: local-only face rows,
//! anonymous clusters, and person labels (Design Law 7).

use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

use tessera_core::{
    CirclePerson, CircleTie, Circles, EarlierFaces, Error, Face, FaceCluster, FaceConsent,
    FaceDestruction, FaceEmbedding, FaceId, FaceStore, FacesForgotten, FacesResponsibility, Merged,
    NamedPerson, NewFace, PersonForgotten, PhotoId, Result, Timestamp, YearCount,
};

use crate::carry::{self, Bounds, SHAPED};
use crate::seal::{self, FaceKey};
use crate::sqlite::SqliteStore;
use crate::vectors::{bytes_to_vec, vec_to_bytes};

/// The columns [`face_row`] reads, over `face f`.
const FACE_COLUMNS: &str =
    "f.id, f.photo_id, f.bbox, f.cluster_id, f.confirmed, length(f.embedding) = 0";

/// A `face` row, as [`FACE_COLUMNS`] selects it.
fn face_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Face> {
    Ok(Face {
        id: FaceId(r.get(0)?),
        photo_id: PhotoId(r.get(1)?),
        bbox: r.get(2)?,
        cluster_id: r.get(3)?,
        confirmed: r.get::<_, i64>(4)? != 0,
        earlier: r.get::<_, i64>(5)? != 0,
    })
}

/// The highest cluster number held by a face, a name or a key.
const MAX_CLUSTER: &str = "SELECT COALESCE(MAX(c), 0) FROM (
        SELECT MAX(cluster_id) AS c FROM face
        UNION ALL SELECT MAX(cluster_id) FROM person
        UNION ALL SELECT MAX(cluster_id) FROM person_key)";

const CONSENT_VERSION: &str = "faces_consent_version";
const CONSENT_AT: &str = "faces_consent_at";
/// When the owner turned faces off: faces are on unless this is set.
const FACES_OFF: &str = "faces_off_at";
/// Where the owner lives, not face data, so it outlives turning faces off.
const REGION: &str = "owner_region";
/// The owner's statement that consent is theirs to get, where the law
/// needs it.
const RESPONSIBLE_VERSION: &str = "faces_responsibility_version";
const RESPONSIBLE_AT: &str = "faces_responsibility_at";
/// Years templates of people never named are kept.
const RETENTION: &str = "faces_retention_years";

/// Note a destruction in the record (see migration 0036).
fn record_destruction(
    conn: &rusqlite::Connection,
    reason: &str,
    templates: u64,
    people: u64,
) -> Result<()> {
    if templates == 0 && people == 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO face_destruction (at, reason, templates, people) VALUES (?1, ?2, ?3, ?4)",
        params![Timestamp::now().0, reason, templates as i64, people as i64],
    )
    .map_err(Error::storage)?;
    Ok(())
}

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

    fn put_faces_in(
        &self,
        photo: PhotoId,
        pass_version: i64,
        frame: Option<(u32, u32)>,
        faces: &[NewFace],
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        // The frame the earlier scan looked at, when it said.
        let earlier_frame: Option<(f64, f64)> = tx
            .query_row(
                "SELECT frame_w, frame_h FROM face_scan WHERE photo_id = ?1",
                [photo.0],
                |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?)),
            )
            .optional()
            .map_err(Error::storage)?
            .and_then(|(w, h)| Some((w? as f64, h? as f64)))
            .filter(|(w, h)| *w > 0.0 && *h > 0.0);
        let new_frame = frame
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| (f64::from(w), f64::from(h)));

        // What the owner made of this photo's earlier faces is carried; the
        // rest was the detector's, and goes.
        tx.execute(
            &format!(
                "DELETE FROM face WHERE id IN
                     (SELECT f.id FROM face f WHERE f.photo_id = ?1 AND NOT {SHAPED})"
            ),
            [photo.0],
        )
        .map_err(Error::storage)?;
        let shaped: Vec<(i64, Option<Bounds>)> = {
            let mut stmt = tx
                .prepare("SELECT id, bbox FROM face WHERE photo_id = ?1 ORDER BY id")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([photo.0], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(Error::storage)?;
            rows.map(|r| r.map(|(id, b)| (id, Bounds::parse(&b))))
                .collect::<rusqlite::Result<_>>()
                .map_err(Error::storage)?
        };
        // Pair by place; a box that cannot be read pairs with nothing.
        let readable: Vec<(usize, Bounds)> = shaped
            .iter()
            .enumerate()
            .filter_map(|(i, (_, b))| b.map(|b| (i, b)))
            .collect();
        let found: Vec<(usize, Bounds)> = faces
            .iter()
            .enumerate()
            .filter_map(|(j, f)| Bounds::parse(&f.bbox).map(|b| (j, b)))
            .collect();
        let pairs = carry::pair_up(
            &readable.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
            earlier_frame,
            &found.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
            new_frame,
        );
        let mut carried_to: HashMap<usize, i64> = HashMap::new();
        let mut matched = vec![false; shaped.len()];
        for (e, n) in pairs {
            let (si, _) = readable[e];
            let (fj, _) = found[n];
            matched[si] = true;
            carried_to.insert(fj, shaped[si].0);
        }

        // Templates go in sealed when the library's are (see `seal`).
        let sealing = Sealing::of(&tx, self)?;
        for (j, face) in faces.iter().enumerate() {
            let template = sealing.seal(photo.0, &vec_to_bytes(&face.embedding))?;
            match carried_to.get(&j) {
                // The same face: its row, cluster and confirmation stay;
                // the box and template are the new detector's.
                Some(id) => tx.execute(
                    "UPDATE face SET bbox = ?2, embedding = ?3 WHERE id = ?1",
                    params![id, face.bbox, template],
                ),
                None => tx.execute(
                    "INSERT INTO face (photo_id, bbox, embedding, cluster_id)
                     VALUES (?1, ?2, ?3, NULL)",
                    params![photo.0, face.bbox, template],
                ),
            }
            .map_err(Error::storage)?;
        }
        // Not found again: kept as an earlier face with no template, since
        // a template from another detector, or from another reading of the
        // file, does not belong to this scan.
        for (i, (id, bounds)) in shaped.iter().enumerate() {
            if matched[i] {
                continue;
            }
            let bbox = bounds.map(|b| carry::into_frame(b, earlier_frame, new_frame).to_json());
            tx.execute(
                "UPDATE face SET embedding = X'', bbox = COALESCE(?2, bbox) WHERE id = ?1",
                params![id, bbox],
            )
            .map_err(Error::storage)?;
        }

        tx.execute(
            "INSERT OR REPLACE INTO face_scan (photo_id, pass_version, scanned_at, frame_w, frame_h)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                photo.0,
                pass_version,
                Timestamp::now().0,
                frame.map(|f| f.0),
                frame.map(|f| f.1)
            ],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn faces_for(&self, photo: PhotoId) -> Result<Vec<Face>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {FACE_COLUMNS} FROM face f WHERE f.photo_id = ?1 ORDER BY f.id"
            ))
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
        // cluster after it was sealed, membership outliving the lock.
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
                 -- Photos with faces waiting to be found again go first: the
                 -- people named in them get their new templates before the
                 -- faces only the new detector sees are grouped, so those
                 -- can join them rather than start someone new.
                 ORDER BY NOT EXISTS (SELECT 1 FROM face f WHERE f.photo_id = p.id), p.id
                 LIMIT ?2",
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
        let sealing = Sealing::of(&conn, self)?;
        let mut stmt = conn
            .prepare(
                "SELECT id, photo_id, embedding, cluster_id FROM face
                 WHERE length(embedding) > 0 ORDER BY id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, photo, bytes, cluster_id) = r.map_err(Error::storage)?;
            out.push(FaceEmbedding {
                id: FaceId(id),
                embedding: bytes_to_vec(&sealing.open(photo, bytes)?),
                cluster_id,
            });
        }
        Ok(out)
    }

    fn max_cluster_id(&self) -> Result<i64> {
        let conn = self.lock();
        conn.query_row(MAX_CLUSTER, [], |r| r.get(0))
            .map_err(Error::storage)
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
                "SELECT {FACE_COLUMNS}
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
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {FACE_COLUMNS} FROM face f WHERE f.id = ?1"),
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
            // Above every number in use or held, so "not them" never lands
            // a face on someone whose faces are, for now, elsewhere.
            None => {
                tx.query_row(MAX_CLUSTER, [], |r| r.get::<_, i64>(0))
                    .map_err(Error::storage)?
                    + 1
            }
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

    fn anchor_peer(&self, peer: tessera_core::PeerId, person_key: Option<&str>) -> Result<()> {
        let conn = self.lock();
        if let Some(key) = person_key {
            let named: bool = conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM person_key k JOIN person p
                                      ON p.cluster_id = k.cluster_id WHERE k.key = ?1)",
                    [key],
                    |r| r.get(0),
                )
                .map_err(Error::storage)?;
            if !named {
                return Err(Error::not_found("named person", key));
            }
        }
        conn.execute(
            "INSERT INTO peer_person (peer_id, person_key, at) VALUES (?1, ?2, ?3)
             ON CONFLICT (peer_id) DO UPDATE SET person_key = ?2, at = ?3",
            params![peer.0, person_key, tessera_core::Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn unanchor_peer(&self, peer: tessera_core::PeerId) -> Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM peer_person WHERE peer_id = ?1", [peer.0])
            .map_err(Error::storage)?;
        Ok(())
    }

    fn peer_anchors(&self) -> Result<Vec<tessera_core::PeerAnchor>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT a.peer_id, a.person_key, k.cluster_id, p.display_name
                 FROM peer_person a
                 LEFT JOIN person_key k ON k.key = a.person_key
                 LEFT JOIN person p ON p.cluster_id = k.cluster_id
                 ORDER BY a.peer_id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (peer, key, cluster, name) = row.map_err(Error::storage)?;
            let person = match (key, cluster, name) {
                (None, _, _) => None,
                (Some(key), Some(cluster_id), Some(name)) => Some(tessera_core::AnchoredPerson {
                    key,
                    cluster_id,
                    name,
                }),
                // A key whose person is gone names no one now.
                (Some(_), _, _) => continue,
            };
            out.push(tessera_core::PeerAnchor {
                peer: tessera_core::PeerId(peer),
                person,
            });
        }
        Ok(out)
    }

    fn face_consent(&self) -> Result<Option<FaceConsent>> {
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

    fn faces_turned_off(&self) -> Result<Option<Timestamp>> {
        let conn = self.lock();
        let at = conn
            .query_row(
                "SELECT value FROM library_meta WHERE key = ?1",
                [FACES_OFF],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(at.map(|at| Timestamp(at.parse().unwrap_or(0))))
    }

    fn turn_faces_on(&self) -> Result<()> {
        self.lock()
            .execute("DELETE FROM library_meta WHERE key = ?1", [FACES_OFF])
            .map_err(Error::storage)?;
        Ok(())
    }

    fn owner_region(&self) -> Result<Option<String>> {
        meta(&self.lock(), REGION)
    }

    fn set_owner_region(&self, region: &str) -> Result<()> {
        if !tessera_core::region::ALL.contains(&region) {
            return Err(Error::InvalidData(format!(
                "not a region Tessera knows: {region}"
            )));
        }
        self.set_meta(REGION, Some(region))
    }

    fn faces_responsibility(&self) -> Result<Option<FacesResponsibility>> {
        let conn = self.lock();
        let (Some(version), Some(at)) = (
            meta(&conn, RESPONSIBLE_VERSION)?,
            meta(&conn, RESPONSIBLE_AT)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(FacesResponsibility {
            version,
            at: Timestamp(at.parse().unwrap_or(0)),
        }))
    }

    fn record_faces_responsibility(&self, version: &str) -> Result<FacesResponsibility> {
        let at = Timestamp::now();
        self.set_meta(RESPONSIBLE_VERSION, Some(version))?;
        self.set_meta(RESPONSIBLE_AT, Some(&at.0.to_string()))?;
        Ok(FacesResponsibility {
            version: version.to_string(),
            at,
        })
    }

    fn retention_years(&self) -> Result<u32> {
        Ok(meta(&self.lock(), RETENTION)?
            .and_then(|y| y.parse().ok())
            .filter(|y| matches!(y, 1 | 3))
            .unwrap_or(tessera_core::DEFAULT_RETENTION_YEARS))
    }

    fn set_retention_years(&self, years: u32) -> Result<()> {
        if !matches!(years, 1 | 3) {
            return Err(Error::InvalidData(
                "templates of people never named are kept one year or three".into(),
            ));
        }
        self.set_meta(RETENTION, Some(&years.to_string()))
    }

    fn expire_unnamed_faces(&self, before: Timestamp) -> Result<u64> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        // Each person never named, by when they were last found.
        let clusters: Vec<i64> = tx
            .prepare(
                "SELECT f.cluster_id FROM face f JOIN face_scan s ON s.photo_id = f.photo_id
                 WHERE f.cluster_id IS NOT NULL
                   AND f.cluster_id NOT IN (SELECT cluster_id FROM person)
                 GROUP BY f.cluster_id HAVING MAX(s.scanned_at) < ?1",
            )
            .and_then(|mut st| {
                st.query_map([before.0], |r| r.get(0))?
                    .collect::<rusqlite::Result<Vec<i64>>>()
            })
            .map_err(Error::storage)?;
        let mut gone = 0u64;
        for c in &clusters {
            gone += tx
                .execute("DELETE FROM face WHERE cluster_id = ?1", [c])
                .map_err(Error::storage)? as u64;
        }
        // Faces never grouped with anyone, found as long ago.
        let loose = tx
            .execute(
                "DELETE FROM face WHERE cluster_id IS NULL AND photo_id IN
                   (SELECT photo_id FROM face_scan WHERE scanned_at < ?1)",
                [before.0],
            )
            .map_err(Error::storage)? as u64;
        gone += loose;
        record_destruction(&tx, "schedule", gone, clusters.len() as u64)?;
        tx.commit().map_err(Error::storage)?;
        Ok(gone)
    }

    fn forget_person(&self, cluster_id: i64) -> Result<PersonForgotten> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let key: Option<String> = tx
            .query_row(
                "SELECT key FROM person_key WHERE cluster_id = ?1",
                [cluster_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)?;
        let templates = tx
            .execute("DELETE FROM face WHERE cluster_id = ?1", [cluster_id])
            .map_err(Error::storage)? as u64;
        tx.execute("DELETE FROM person WHERE cluster_id = ?1", [cluster_id])
            .map_err(Error::storage)?;
        tx.execute("DELETE FROM person_key WHERE cluster_id = ?1", [cluster_id])
            .map_err(Error::storage)?;
        tx.execute(
            "DELETE FROM correction WHERE target = ?1",
            [format!("person:{cluster_id}")],
        )
        .map_err(Error::storage)?;
        let mut anchors = 0;
        if let Some(key) = &key {
            anchors = tx
                .execute("DELETE FROM peer_person WHERE person_key = ?1", [key])
                .map_err(Error::storage)? as u64;
            // Suggestions about them, answered: their keys name them.
            tx.execute(
                "DELETE FROM correction WHERE target = ?1 OR target LIKE ?2 OR target LIKE ?3",
                params![
                    format!("suggestion:faded:{key}"),
                    format!("suggestion:together:{key}+%"),
                    format!("suggestion:together:%+{key}"),
                ],
            )
            .map_err(Error::storage)?;
        }
        // What agents asked about them, in the audit log.
        tx.execute(
            "UPDATE mcp_audit SET args_json = '{\"forgotten\":\"a person was forgotten\"}'
             WHERE json_valid(args_json)
               AND ((tool IN ('get_person', 'label_cluster')
                     AND json_extract(args_json, '$.cluster_id') = ?1)
                 OR (tool = 'navigate_to'
                     AND lower(trim(json_extract(args_json, '$.target'))) IN (?2, ?3)))",
            params![
                cluster_id,
                format!("person/{cluster_id}"),
                format!("person:{cluster_id}")
            ],
        )
        .map_err(Error::storage)?;
        record_destruction(&tx, "person", templates, 1)?;
        tx.commit().map_err(Error::storage)?;
        Ok(PersonForgotten { templates, anchors })
    }

    fn face_destructions(&self, limit: usize) -> Result<Vec<FaceDestruction>> {
        let conn = self.lock();
        let mut st = conn
            .prepare(
                "SELECT at, reason, templates, people FROM face_destruction
                 ORDER BY id DESC LIMIT ?1",
            )
            .map_err(Error::storage)?;
        let rows = st
            .query_map([limit as i64], |r| {
                Ok(FaceDestruction {
                    at: Timestamp(r.get(0)?),
                    reason: r.get(1)?,
                    templates: r.get::<_, i64>(2)? as u64,
                    people: r.get::<_, i64>(3)? as u64,
                })
            })
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Error::storage)
    }

    fn forget_faces(&self) -> Result<FacesForgotten> {
        let (faces, names) = {
            let mut conn = self.lock();
            // Deleted content is overwritten as it goes, not merely unlinked.
            conn.execute_batch("PRAGMA secure_delete = ON;")
                .map_err(Error::storage)?;
            let tx = conn.transaction().map_err(Error::storage)?;
            let faces = tx.execute("DELETE FROM face", []).map_err(Error::storage)? as u64;
            let names = tx
                .execute("DELETE FROM person", [])
                .map_err(Error::storage)? as u64;
            for statement in carry::FORGOTTEN {
                tx.execute(statement, []).map_err(Error::storage)?;
            }
            record_destruction(&tx, "faces_off", faces, names)?;
            for key in [
                CONSENT_VERSION,
                CONSENT_AT,
                RESPONSIBLE_VERSION,
                RESPONSIBLE_AT,
                "provider:faces",
                seal::SEALED,
                seal::KEY_ID,
            ] {
                tx.execute("DELETE FROM library_meta WHERE key = ?1", [key])
                    .map_err(Error::storage)?;
            }
            // Off until the owner turns them on again: in the same
            // transaction, so faces never come back on by themselves.
            tx.execute(
                "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, ?2)",
                params![FACES_OFF, Timestamp::now().0.to_string()],
            )
            .map_err(Error::storage)?;
            // Should the rewrite below not finish, the next open does it.
            tx.execute(
                "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, '1')",
                [carry::SCRUB_PENDING],
            )
            .map_err(Error::storage)?;
            tx.commit().map_err(Error::storage)?;
            // Left on: every delete in the library overwrites (see `sqlite`).
            (faces, names)
        };
        self.set_face_key(None);
        let scrubbed = self.scrub_deleted_faces()?;
        Ok(FacesForgotten {
            faces,
            names,
            scrubbed,
        })
    }

    fn earlier_faces(&self, pass_version: i64) -> Result<EarlierFaces> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COALESCE(SUM(s.pass_version IS NULL OR s.pass_version < ?1), 0),
                    COALESCE(SUM(s.pass_version >= ?1), 0)
             FROM face f LEFT JOIN face_scan s ON s.photo_id = f.photo_id
             WHERE length(f.embedding) = 0",
            [pass_version],
            |r| {
                Ok(EarlierFaces {
                    waiting: r.get::<_, i64>(0)? as u64,
                    not_found: r.get::<_, i64>(1)? as u64,
                })
            },
        )
        .map_err(Error::storage)
    }

    fn face_count(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM face", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}

/// How templates are written and read in this library right now.
enum Sealing {
    /// Sealed, with the key loaded.
    Key(std::sync::Arc<FaceKey>),
    /// Sealed, and no key loaded: no template may be written or read.
    Locked,
    /// Never sealed: a library from before sealing, or one in a test that
    /// never asked for it. Sealed the moment a key is installed.
    Clear,
}

impl Sealing {
    fn of(conn: &rusqlite::Connection, store: &SqliteStore) -> Result<Self> {
        Ok(match store.face_key() {
            Some(key) => Sealing::Key(key),
            None if is_sealed(conn)? => Sealing::Locked,
            None => Sealing::Clear,
        })
    }

    fn locked() -> Error {
        Error::InvalidData(
            "face templates are sealed and their key is not loaded — faces are paused".into(),
        )
    }

    fn seal(&self, photo: i64, plain: &[u8]) -> Result<Vec<u8>> {
        if plain.is_empty() {
            return Ok(Vec::new());
        }
        match self {
            Sealing::Key(key) => seal::seal(key, photo, plain),
            Sealing::Locked => Err(Self::locked()),
            Sealing::Clear => Ok(plain.to_vec()),
        }
    }

    fn open(&self, photo: i64, stored: Vec<u8>) -> Result<zeroize::Zeroizing<Vec<u8>>> {
        match self {
            Sealing::Key(key) => seal::open(key, photo, &stored),
            Sealing::Locked => Err(Self::locked()),
            Sealing::Clear => Ok(zeroize::Zeroizing::new(stored)),
        }
    }
}

fn is_sealed(conn: &rusqlite::Connection) -> Result<bool> {
    meta(conn, seal::SEALED).map(|v| v.is_some())
}

fn meta(conn: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM library_meta WHERE key = ?1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(Error::storage)
}

/// Templates sealed at rest: the key's comings and goings (see `seal`).
impl SqliteStore {
    /// A face-layer note the daemon keeps in the library (`library_meta`).
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        meta(&self.lock(), key)
    }

    /// Set, or with `None` clear, such a note.
    pub fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        let conn = self.lock();
        match value {
            Some(v) => conn.execute(
                "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, ?2)",
                params![key, v],
            ),
            None => conn.execute("DELETE FROM library_meta WHERE key = ?1", [key]),
        }
        .map(|_| ())
        .map_err(Error::storage)
    }

    /// Whether this library's templates are sealed.
    pub fn faces_sealed(&self) -> Result<bool> {
        is_sealed(&self.lock())
    }

    /// Whether the face key is loaded.
    pub fn face_key_loaded(&self) -> bool {
        self.face_key().is_some()
    }

    /// The name this library's face key goes by in the keychain, made the
    /// first time it is asked for: random, so it says nothing about whose
    /// library it is.
    pub fn face_key_id(&self) -> Result<String> {
        let conn = self.lock();
        if let Some(id) = meta(&conn, seal::KEY_ID)? {
            return Ok(id);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|e| Error::InvalidData(format!("no randomness for a key name: {e}")))?;
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        conn.execute(
            "INSERT INTO library_meta (key, value) VALUES (?1, ?2)",
            params![seal::KEY_ID, id],
        )
        .map_err(Error::storage)?;
        Ok(id)
    }

    /// Load the face key, for the face pass to use.
    ///
    /// A library whose templates are sealed checks that this key opens
    /// them, and refuses it if not. One whose templates are not yet sealed
    /// (from before sealing) has every template sealed under it now, in
    /// one transaction, and then the database rewritten so the templates
    /// as they were are not left behind in it. Returns how many were
    /// sealed now.
    pub fn install_face_key(&self, key: FaceKey) -> Result<u64> {
        let sealed_now = {
            let mut conn = self.lock();
            let tx = conn.transaction().map_err(Error::storage)?;
            let rows: Vec<(i64, i64, Vec<u8>)> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT id, photo_id, embedding FROM face
                         WHERE length(embedding) > 0 ORDER BY id",
                    )
                    .map_err(Error::storage)?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map_err(Error::storage)?;
                rows.collect::<rusqlite::Result<_>>()
                    .map_err(Error::storage)?
            };
            let sealed_now = if is_sealed(&tx)? {
                // Every template must open: one that does not was sealed
                // under another key, and none of them should be trusted.
                for (_, photo, blob) in &rows {
                    seal::open(&key, *photo, blob)?;
                }
                0
            } else {
                for (id, photo, plain) in &rows {
                    tx.execute(
                        "UPDATE face SET embedding = ?2 WHERE id = ?1",
                        params![id, seal::seal(&key, *photo, plain)?],
                    )
                    .map_err(Error::storage)?;
                }
                tx.execute(
                    "INSERT INTO library_meta (key, value) VALUES (?1, '1')",
                    [seal::SEALED],
                )
                .map_err(Error::storage)?;
                if !rows.is_empty() {
                    tx.execute(
                        "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, '1')",
                        [carry::SCRUB_PENDING],
                    )
                    .map_err(Error::storage)?;
                }
                rows.len() as u64
            };
            tx.commit().map_err(Error::storage)?;
            sealed_now
        };
        self.set_face_key(Some(key));
        if sealed_now > 0 {
            self.scrub_deleted_faces()?;
        }
        Ok(sealed_now)
    }

    /// Forget the loaded key: the face pass cannot write or read a template
    /// until one is installed again.
    pub fn drop_face_key(&self) {
        self.set_face_key(None);
    }

    /// The key is gone (taken out of the keychain, or a keychain that
    /// lost it), so no template can be read again. What the owner made of
    /// the faces does not need one and stays: every face they shaped keeps
    /// its person, waiting as an *earlier* face to be found again, exactly
    /// as a new detector would find it; the rest go, and every photo is due
    /// again. Shares by person hold what they held meanwhile.
    pub fn face_templates_lost(&self) -> Result<()> {
        self.set_face_key(None);
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for statement in carry::faces_again() {
            tx.execute(&statement, []).map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }
}

impl SqliteStore {
    /// Finish a withdrawal: see [`scrub`].
    pub(crate) fn scrub_deleted_faces(&self) -> Result<bool> {
        let conn = self.lock();
        scrub(&conn)
    }
}

/// Rewrite the database after faces were turned off, so the templates,
/// boxes and names it deleted are not left behind in it (in the free pages
/// a delete leaves, in the space a row update leaves inside a page, or in
/// the write-ahead log) where a tool reading the file could still find
/// them. `VACUUM` builds the database afresh from what remains; a
/// truncating checkpoint folds that into the file and empties the log.
///
/// Returns whether it finished. Another program holding the database open
/// (the stdio agent server, a backup reading it) can keep the log from
/// being emptied; then the flag stays, and the next open finishes it. A
/// library with no withdrawal owed does nothing.
pub(crate) fn scrub(conn: &rusqlite::Connection) -> Result<bool> {
    let owed = conn
        .query_row(
            "SELECT 1 FROM library_meta WHERE key = ?1",
            [carry::SCRUB_PENDING],
            |_| Ok(()),
        )
        .optional()
        .map_err(Error::storage)?
        .is_some();
    if !owed {
        return Ok(true);
    }
    let busy = |e: &rusqlite::Error| {
        matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    };
    let checkpoint = || -> Result<bool> {
        let blocked: i64 = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(blocked == 0)
    };
    match conn.execute_batch("VACUUM;") {
        Ok(()) => {}
        Err(e) if busy(&e) => return Ok(false),
        Err(e) => return Err(Error::storage(e)),
    }
    if !checkpoint()? {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM library_meta WHERE key = ?1",
        [carry::SCRUB_PENDING],
    )
    .map_err(Error::storage)?;
    checkpoint()
}
