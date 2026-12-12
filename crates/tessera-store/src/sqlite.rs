//! SQLite implementation of the `tessera-core` storage traits.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, RwLock};

use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OptionalExtension, Row};
use tessera_core::{
    Album, AlbumId, AlbumKind, AlbumStore, ContentHash, DeviceId, Error, ExifEntry, Location,
    NearDuplicate, NewAlbum, NewPhoto, Phash, Photo, PhotoId, PhotoStatus, PhotoStore, PlaceSource,
    Result, SensitivityTier, Timestamp, VaultId,
};

use crate::migrations;

/// The columns of `photo`, in the order [`map_raw`] expects.
pub(crate) const PHOTO_COLS: &str =
    "id, content_hash, phash, file_path, taken_at, imported_at, width, \
                          height, mime, device_id, live_photo_pair_id, sensitivity_tier, \
                          vault_id, status, quality_json";

/// A SQLite-backed Tessera store. Cloneable access is via `&self`; the connection
/// is guarded by a mutex so the type is `Send + Sync` for the future daemon.
#[derive(Debug)]
pub struct SqliteStore {
    conn: Mutex<Connection>,
    /// The vaults that are open right now (spec §9.1).
    ///
    /// Kept in memory rather than read per query, because every view asks
    /// this question and most libraries have no vaults at all. Seeded at open
    /// from the vaults the owner said should not re-seal themselves; every
    /// other vault starts locked, which is what makes a restart a way out of
    /// having left one open.
    unlocked: RwLock<HashSet<i64>>,
    /// The key face templates are sealed under, while the face pass may
    /// use it (see `seal`). Never on disk here: the daemon brings it from
    /// the system keychain.
    face_key: RwLock<Option<std::sync::Arc<crate::seal::FaceKey>>>,
    /// Which photos each capability's brain may be given: set by the
    /// daemon from what the owner chose (see `reach_sql`). A capability not
    /// here is done on this computer and may be given every photo.
    reach: RwLock<std::collections::HashMap<tessera_core::Capability, tessera_core::Reach>>,
    /// The library key the database was opened with: `None` for one that
    /// is not encrypted (an in-memory one, a test's, or a library whose
    /// keychain could not keep a key yet).
    library: Option<crate::library_key::LibrarySecret>,
}

impl SqliteStore {
    /// Open (creating if needed) a database at `path` and run migrations.
    ///
    /// The database holds what only its owner should read: face templates
    /// above all (Design Law 7), so on Unix it is created readable and
    /// writable by this user alone, and an existing one that others could
    /// read is made so; its write-ahead log and shared-memory index take the
    /// same permissions from it.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let path = path.as_ref();
        private::create(path)?;
        let conn = Connection::open(path).map_err(Error::storage)?;
        let store = Self::init(conn, None)?;
        private::tighten(path)?;
        Ok(store)
    }

    /// Open (creating if needed) a database encrypted under `secret` (see
    /// `library_key`). `None` when the key does not open it: another
    /// library's words, or a key for a database since replaced.
    pub fn open_encrypted(
        path: impl AsRef<std::path::Path>,
        secret: crate::library_key::LibrarySecret,
    ) -> Result<Option<Self>> {
        let path = path.as_ref();
        private::create(path)?;
        let conn = Connection::open(path).map_err(Error::storage)?;
        key(&conn, &secret)?;
        // The key is only tried at the first read: a wrong one reads as a
        // file that is not a database.
        match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        }) {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::NotADatabase =>
            {
                return Ok(None)
            }
            Err(e) => return Err(Error::storage(e)),
        }
        let store = Self::init(conn, Some(secret))?;
        private::tighten(path)?;
        Ok(Some(store))
    }

    /// Whether the database is encrypted.
    pub fn encrypted(&self) -> bool {
        self.library.is_some()
    }

    /// The recovery words of the key the database was opened with.
    pub fn recovery_words(&self) -> Option<zeroize::Zeroizing<String>> {
        self.library.as_ref().map(|s| s.words())
    }

    /// The key the library's own files are sealed under, when the database
    /// is encrypted.
    pub fn file_key(&self) -> Option<tessera_core::sealed::FileKey> {
        self.library.as_ref().map(|s| s.file_key())
    }

    /// Open a private in-memory database (used by tests and the example).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(Error::storage)?;
        Self::init(conn, None)
    }

    fn init(conn: Connection, library: Option<crate::library_key::LibrarySecret>) -> Result<Self> {
        // Deleted content is overwritten, not merely unlinked. This applies
        // to everything, not only faces: what the owner deletes is gone from
        // the file too.
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;\nPRAGMA journal_mode = WAL;\nPRAGMA secure_delete = ON;",
        )
        .map_err(Error::storage)?;
        register_functions(&conn)?;
        migrations::run(&conn)?;
        // A withdrawal of faces whose rewrite could not finish is finished
        // now; if something still holds the file, the next open tries again.
        let _ = crate::faces::scrub(&conn);
        // A vault that re-seals itself always starts sealed; only one the
        // owner deliberately left open comes back open.
        let mut open = HashSet::new();
        {
            let mut stmt = conn
                .prepare("SELECT id FROM vault WHERE relock_on_restart = 0 AND unlocked = 1")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([], |r| r.get::<_, i64>(0))
                .map_err(Error::storage)?;
            for r in rows {
                open.insert(r.map_err(Error::storage)?);
            }
        }
        Ok(Self {
            conn: Mutex::new(conn),
            unlocked: RwLock::new(open),
            face_key: RwLock::new(None),
            reach: RwLock::default(),
            library,
        })
    }

    /// The face key, when one is loaded.
    pub(crate) fn face_key(&self) -> Option<std::sync::Arc<crate::seal::FaceKey>> {
        self.face_key
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_face_key(&self, key: Option<crate::seal::FaceKey>) {
        *self.face_key.write().unwrap_or_else(|e| e.into_inner()) = key.map(std::sync::Arc::new);
    }

    pub(crate) fn open_vaults(&self) -> HashSet<i64> {
        self.unlocked
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Say which photos `capability`'s brain may be given. `None`: every
    /// photo, a brain on this computer.
    pub fn set_reach(
        &self,
        capability: tessera_core::Capability,
        reach: Option<tessera_core::Reach>,
    ) {
        let mut held = self.reach.write().unwrap_or_else(|e| e.into_inner());
        match reach {
            Some(reach) => held.insert(capability, reach),
            None => held.remove(&capability),
        };
    }

    /// Which photos `capability`'s brain may be given, as a SQL condition
    /// on the photo row `alias`. Every pass that can be done by a brain off
    /// this computer selects its work through this, so a photo held back
    /// is not "pending" anywhere, not in a count, not in a batch.
    ///
    /// Held back unless ticked:
    /// - sensitive photos, and screenshots and documents: whether one
    ///   holds a conversation or a passport is only known once it has been
    ///   read, so it is not sent to be read. This also means nothing goes
    ///   before the appearance pass (local, pixels only) has looked at it
    ///   and tiered it.
    /// - photos in vaults. Ticked, only those in a vault that is open.
    pub(crate) fn reach_sql(&self, alias: &str, capability: tessera_core::Capability) -> String {
        let reach = self
            .reach
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&capability)
            .copied();
        let Some(reach) = reach else {
            return "1".to_string();
        };
        let mut parts = Vec::new();
        if !reach.sensitive {
            parts.push(format!(
                "{alias}.sensitivity_tier NOT IN ('sensitive', 'vaulted')
                 AND EXISTS (SELECT 1 FROM appearance r_a
                             WHERE r_a.photo_id = {alias}.id AND r_a.kind = 'photo')"
            ));
        }
        if reach.vaulted {
            parts.push(self.visible(alias));
        } else {
            parts.push(format!(
                "+{alias}.vault_id IS NULL AND {alias}.sensitivity_tier <> 'vaulted'"
            ));
        }
        format!("({})", parts.join(" AND "))
    }

    /// What the cloud warning counts: the photos a brain off this computer
    /// would be given with nothing ticked, then how many each tick-box
    /// concerns, marked sensitive; screenshots and documents (and anything
    /// the local appearance pass has not looked at yet); in a vault.
    pub fn reach_counts(&self) -> Result<(u64, u64, u64, u64)> {
        let conn = self.lock();
        conn.query_row(
            "SELECT
                 COALESCE(SUM(p.sensitivity_tier NOT IN ('sensitive', 'vaulted')
                              AND p.vault_id IS NULL
                              AND EXISTS (SELECT 1 FROM appearance a
                                          WHERE a.photo_id = p.id AND a.kind = 'photo')), 0),
                 COALESCE(SUM(p.sensitivity_tier IN ('sensitive', 'vaulted')), 0),
                 COALESCE(SUM(NOT EXISTS (SELECT 1 FROM appearance a
                                          WHERE a.photo_id = p.id AND a.kind = 'photo')), 0),
                 COALESCE(SUM(p.vault_id IS NOT NULL), 0)
             FROM photo p WHERE p.status = 'active'",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                ))
            },
        )
        .map_err(Error::storage)
    }

    /// How many active photos `capability`'s brain is not given.
    pub fn held_back(&self, capability: tessera_core::Capability) -> Result<u64> {
        let reach = self.reach_sql("p", capability);
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT COUNT(*) FROM photo p WHERE p.status = 'active' AND NOT ({reach})"),
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    pub(crate) fn set_open_vaults(&self, f: impl FnOnce(&mut HashSet<i64>)) {
        let mut guard = self.unlocked.write().unwrap_or_else(|e| e.into_inner());
        f(&mut guard);
    }

    /// The condition that makes a query answer only with what can be seen.
    ///
    /// Every query that answers *what is in the library* carries this, and it
    /// is written in exactly one place so the answer cannot drift between
    /// them, which is how a vaulted frame once came to stand for a burst in
    /// the grid while the same daemon refused its pixels.
    ///
    /// The ids are integers this process owns, so the list is built by
    /// formatting rather than binding; there is nothing here a caller can
    /// reach.
    ///
    /// The unary `+` keeps SQLite from answering it with `idx_photo_vault`.
    /// Nearly every photo is in no vault, so that index narrows nothing,
    /// but the planner took it anyway, and then sorted the whole library to
    /// page the timeline instead of walking `idx_photo_timeline`: page 51
    /// took longer than reading all 50,000 photos.
    pub(crate) fn visible(&self, alias: &str) -> String {
        let open = self.open_vaults();
        if open.is_empty() {
            return format!("+{alias}.vault_id IS NULL");
        }
        let ids: Vec<String> = open.iter().map(|v| v.to_string()).collect();
        format!(
            "(+{alias}.vault_id IS NULL OR +{alias}.vault_id IN ({}))",
            ids.join(",")
        )
    }

    /// Rewrite the database file, so nothing deleted is left in its free
    /// space or its write-ahead log. Returns whether it could: another
    /// program holding the file open stops it, and the next open tries
    /// again.
    pub fn scrub(&self) -> Result<bool> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, '1')",
            [crate::carry::SCRUB_PENDING],
        )
        .map_err(Error::storage)?;
        crate::faces::scrub(&conn)
    }

    /// Fold the write-ahead log into the database and empty it, so the
    /// page images it keeps of what was since deleted go too. Cheap; the
    /// daemon does it every few minutes. Returns whether it could empty it.
    pub fn checkpoint(&self) -> Result<bool> {
        let blocked: i64 = self
            .lock()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(blocked == 0)
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        // Recover from a poisoned mutex rather than cascading the panic.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Rebuild the full-text row for a photo from its filename, location, EXIF,
    /// and captions.
    pub(crate) fn reindex_fts(conn: &Connection, id: PhotoId) -> Result<()> {
        // Whatever is searchable about this photo has just changed, so any
        // vector made from its words (`text:` models) is of the old words:
        // it goes, and the words pass makes a new one.
        conn.execute(
            "DELETE FROM embedding WHERE photo_id = ?1 AND model LIKE 'text:%'",
            [id.0],
        )
        .map_err(Error::storage)?;
        let file_path: Option<String> = conn
            .query_row("SELECT file_path FROM photo WHERE id = ?1", [id.0], |r| {
                r.get(0)
            })
            .optional()
            .map_err(Error::storage)?;
        let Some(file_path) = file_path else {
            return Ok(());
        };

        let mut parts: Vec<String> = Vec::new();
        if let Some(name) = std::path::Path::new(&file_path)
            .file_name()
            .and_then(|s| s.to_str())
        {
            parts.push(name.to_string());
        }
        parts.push(file_path);

        if let Some((place, admin, country)) = conn
            .query_row(
                "SELECT place_name, admin_area, country FROM location WHERE photo_id = ?1",
                [id.0],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(Error::storage)?
        {
            parts.extend([place, admin, country].into_iter().flatten());
        }

        {
            let mut stmt = conn
                .prepare("SELECT value FROM exif WHERE photo_id = ?1")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([id.0], |r| r.get::<_, String>(0))
                .map_err(Error::storage)?;
            for v in rows {
                parts.push(v.map_err(Error::storage)?);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT text FROM caption WHERE photo_id = ?1")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([id.0], |r| r.get::<_, String>(0))
                .map_err(Error::storage)?;
            for v in rows {
                parts.push(v.map_err(Error::storage)?);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT text FROM ocr_text WHERE photo_id = ?1 ORDER BY seq")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([id.0], |r| r.get::<_, String>(0))
                .map_err(Error::storage)?;
            for v in rows {
                parts.push(v.map_err(Error::storage)?);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT DISTINCT tag FROM tag WHERE photo_id = ?1")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([id.0], |r| r.get::<_, String>(0))
                .map_err(Error::storage)?;
            for v in rows {
                parts.push(v.map_err(Error::storage)?);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT name FROM photo_color WHERE photo_id = ?1")
                .map_err(Error::storage)?;
            let rows = stmt
                .query_map([id.0], |r| r.get::<_, String>(0))
                .map_err(Error::storage)?;
            for v in rows {
                parts.push(v.map_err(Error::storage)?);
            }
        }

        // Only the *non-default* kinds are worth indexing: every photograph
        // would otherwise carry the token "photo" and match everything.
        if let Some(kind) = conn
            .query_row(
                "SELECT kind FROM appearance WHERE photo_id = ?1 AND kind <> 'photo'",
                [id.0],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(Error::storage)?
        {
            parts.push(kind);
        }

        let body = parts.join(" ");
        conn.execute("DELETE FROM photo_fts WHERE rowid = ?1", [id.0])
            .map_err(Error::storage)?;
        conn.execute(
            "INSERT INTO photo_fts (rowid, body) VALUES (?1, ?2)",
            params![id.0, body],
        )
        .map_err(Error::storage)?;
        Ok(())
    }
}

/// Native-typed projection of a `photo` row, converted to [`Photo`] by [`raw_to_photo`].
pub(crate) struct RawPhoto {
    id: i64,
    content_hash: Vec<u8>,
    phash: Option<i64>,
    file_path: String,
    taken_at: Option<i64>,
    imported_at: i64,
    width: Option<i64>,
    height: Option<i64>,
    mime: String,
    device_id: Option<String>,
    live_photo_pair_id: Option<String>,
    sensitivity_tier: String,
    vault_id: Option<i64>,
    status: String,
    quality_json: Option<String>,
}

pub(crate) fn map_raw(row: &Row) -> rusqlite::Result<RawPhoto> {
    Ok(RawPhoto {
        id: row.get(0)?,
        content_hash: row.get(1)?,
        phash: row.get(2)?,
        file_path: row.get(3)?,
        taken_at: row.get(4)?,
        imported_at: row.get(5)?,
        width: row.get(6)?,
        height: row.get(7)?,
        mime: row.get(8)?,
        device_id: row.get(9)?,
        live_photo_pair_id: row.get(10)?,
        sensitivity_tier: row.get(11)?,
        vault_id: row.get(12)?,
        status: row.get(13)?,
        quality_json: row.get(14)?,
    })
}

pub(crate) fn raw_to_photo(raw: RawPhoto) -> Result<Photo> {
    Ok(Photo {
        id: PhotoId(raw.id),
        content_hash: ContentHash::from_slice(&raw.content_hash)?,
        phash: raw.phash.map(Phash::from_i64),
        file_path: raw.file_path,
        taken_at: raw.taken_at.map(Timestamp),
        imported_at: Timestamp(raw.imported_at),
        width: raw.width.map(|v| v as u32),
        height: raw.height.map(|v| v as u32),
        mime: raw.mime,
        device_id: raw.device_id.map(DeviceId),
        live_photo_pair_id: raw.live_photo_pair_id,
        sensitivity_tier: SensitivityTier::parse(&raw.sensitivity_tier)?,
        vault: raw.vault_id.map(VaultId),
        status: PhotoStatus::parse(&raw.status)?,
        // Unreadable quality JSON is missing quality, not a broken photo:
        // an older row written before this existed is perfectly fine.
        quality: raw
            .quality_json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok()),
    })
}

fn register_functions(conn: &Connection) -> Result<()> {
    // hamming(a, b): popcount of the XOR of two i64-encoded perceptual hashes.
    conn.create_scalar_function(
        "hamming",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let a: i64 = ctx.get(0)?;
            let b: i64 = ctx.get(1)?;
            Ok(i64::from((a ^ b).count_ones()))
        },
    )
    .map_err(Error::storage)?;
    Ok(())
}

/// Turn arbitrary user input into a safe FTS5 query: each alphanumeric token is
/// quoted and implicitly ANDed, so punctuation and FTS operators in user input
/// can never cause a query syntax error.
fn build_fts_query(input: &str) -> String {
    let mut out = String::new();
    for token in input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('"');
        out.push_str(token);
        out.push('"');
    }
    out
}

impl PhotoStore for SqliteStore {
    fn insert_photo(&self, new: &NewPhoto) -> Result<PhotoId> {
        let conn = self.lock();
        let imported = new.imported_at.unwrap_or_else(Timestamp::now);
        let ch = new.content_hash.as_slice();
        let phash = new.phash.map(Phash::to_i64);
        let taken = new.taken_at.map(|t| t.0);
        let device = new.device_id.as_ref().map(|d| d.0.as_str());
        let tier = new.sensitivity_tier.as_str();
        let status = PhotoStatus::Active.as_str();

        conn.execute(
            "INSERT INTO photo
               (content_hash, phash, file_path, taken_at, imported_at, width, height, mime,
                device_id, live_photo_pair_id, sensitivity_tier, vault_id, status, quality_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                ch,
                phash,
                &new.file_path,
                taken,
                imported.0,
                new.width,
                new.height,
                &new.mime,
                device,
                &new.live_photo_pair_id,
                tier,
                new.vault.map(|v| v.0),
                status,
                new.quality
                    .as_ref()
                    .and_then(|q| serde_json::to_string(q).ok()),
            ],
        )
        .map_err(Error::storage)?;

        let id = PhotoId(conn.last_insert_rowid());
        Self::reindex_fts(&conn, id)?;
        Ok(id)
    }

    fn get_photo(&self, id: PhotoId) -> Result<Option<Photo>> {
        let conn = self.lock();
        let raw = conn
            .query_row(
                &format!("SELECT {PHOTO_COLS} FROM photo WHERE id = ?1"),
                [id.0],
                map_raw,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(raw_to_photo).transpose()
    }

    fn find_by_content_hash(&self, hash: &ContentHash) -> Result<Option<Photo>> {
        let conn = self.lock();
        let raw = conn
            .query_row(
                &format!("SELECT {PHOTO_COLS} FROM photo WHERE content_hash = ?1"),
                [hash.as_slice()],
                map_raw,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(raw_to_photo).transpose()
    }

    fn find_near_duplicates(&self, phash: Phash, max_distance: u32) -> Result<Vec<NearDuplicate>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PHOTO_COLS}, hamming(phash, ?1) AS dist
                 FROM photo
                 WHERE phash IS NOT NULL AND hamming(phash, ?1) <= ?2
                 ORDER BY dist ASC, id ASC"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![phash.to_i64(), i64::from(max_distance)], |row| {
                // By name, not by index: a positional read here silently
                // depends on how many columns PHOTO_COLS happens to have, and
                // breaks the day one is added.
                Ok((map_raw(row)?, row.get::<_, i64>("dist")?))
            })
            .map_err(Error::storage)?;

        let mut out = Vec::new();
        for r in rows {
            let (raw, dist) = r.map_err(Error::storage)?;
            out.push(NearDuplicate {
                photo: raw_to_photo(raw)?,
                distance: dist as u32,
            });
        }
        Ok(out)
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<PhotoId>> {
        let fts = build_fts_query(query);
        if fts.is_empty() {
            return Ok(Vec::new());
        }
        // A photo the owner has put away is still indexed (locking a vault
        // hides a photo, it does not make the library forget what is in it),
        // so the filter belongs on the answer, not on the index. Joining
        // `photo` also means the limit counts photos the owner can see rather
        // than rows the index happened to match.
        let visible = self.visible("p");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT f.rowid FROM photo_fts f
                 JOIN photo p ON p.id = f.rowid
                 WHERE photo_fts MATCH ?1 AND {visible}
                 ORDER BY rank LIMIT ?2"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![fts, limit as i64], |row| row.get::<_, i64>(0))
            .map_err(Error::storage)?;

        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn set_location(&self, photo: PhotoId, location: &Location) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO location
               (photo_id, lat, lon, alt, geohash, place_name, admin_area, country,
                place_source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(photo_id) DO UPDATE SET
               lat = excluded.lat, lon = excluded.lon, alt = excluded.alt,
               geohash = excluded.geohash, place_name = excluded.place_name,
               admin_area = excluded.admin_area, country = excluded.country,
               place_source = excluded.place_source",
            params![
                photo.0,
                location.lat,
                location.lon,
                location.alt,
                &location.geohash,
                &location.place_name,
                &location.admin_area,
                &location.country,
                location.place_source.map(|s| s.as_str()),
            ],
        )
        .map_err(Error::storage)?;
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn add_exif(&self, photo: PhotoId, entries: &[ExifEntry]) -> Result<()> {
        let conn = self.lock();
        {
            let mut stmt = conn
                .prepare("INSERT INTO exif (photo_id, key, value) VALUES (?1, ?2, ?3)")
                .map_err(Error::storage)?;
            for e in entries {
                stmt.execute(params![photo.0, &e.key, &e.value])
                    .map_err(Error::storage)?;
            }
        }
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn count(&self) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM photo", [], |r| r.get(0))
            .map_err(Error::storage)?;
        Ok(n as u64)
    }

    fn timeline_page(
        &self,
        before: Option<(Timestamp, PhotoId)>,
        limit: usize,
    ) -> Result<Vec<Photo>> {
        let visible = self.visible("photo");
        let conn = self.lock();
        // The tie-break on id is what makes a burst pageable: a dozen photos
        // can share one timestamp, and ordering by time alone would let a page
        // boundary fall inside them and lose some.
        let (cursor_ts, cursor_id) = match before {
            Some((ts, id)) => (ts.0, id.0),
            None => (i64::MAX, i64::MAX),
        };
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PHOTO_COLS} FROM photo
                 WHERE status = 'active' AND {visible}
                   AND (COALESCE(taken_at, imported_at) < ?1
                        OR (COALESCE(taken_at, imported_at) = ?1 AND id < ?2))
                 ORDER BY COALESCE(taken_at, imported_at) DESC, id DESC
                 LIMIT ?3"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![cursor_ts, cursor_id, limit as i64], map_raw)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(raw_to_photo(r.map_err(Error::storage)?)?);
        }
        Ok(out)
    }

    /// How many photos there are to look at.
    ///
    /// A count is a view like any other: "1,204 photos" over a timeline
    /// holding 1,198 is the vault showing through as arithmetic.
    fn count_active(&self) -> Result<u64> {
        let visible = self.visible("photo");
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT COUNT(*) FROM photo WHERE status = 'active' AND {visible}"),
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn list_active_by_time(&self) -> Result<Vec<Photo>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PHOTO_COLS} FROM photo
                 WHERE status = 'active' AND taken_at IS NOT NULL
                 ORDER BY taken_at, id"
            ))
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], map_raw).map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(raw_to_photo(r.map_err(Error::storage)?)?);
        }
        Ok(out)
    }

    fn list_active(&self) -> Result<Vec<Photo>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PHOTO_COLS} FROM photo
                 WHERE status = 'active'
                 ORDER BY taken_at IS NULL, taken_at, id"
            ))
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], map_raw).map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(raw_to_photo(r.map_err(Error::storage)?)?);
        }
        Ok(out)
    }

    fn find_by_path(&self, file_path: &str) -> Result<Option<Photo>> {
        let conn = self.lock();
        let raw = conn
            .query_row(
                &format!("SELECT {PHOTO_COLS} FROM photo WHERE file_path = ?1"),
                [file_path],
                map_raw,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(raw_to_photo).transpose()
    }

    fn set_file_path(&self, photo: PhotoId, file_path: &str) -> Result<()> {
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE photo SET file_path = ?2 WHERE id = ?1",
                params![photo.0, file_path],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("photo", photo.0));
        }
        // The path is indexed text: a moved file must be findable by its new
        // name, and must stop answering to its old one.
        Self::reindex_fts(&conn, photo)?;
        Ok(())
    }

    fn set_status(&self, photo: PhotoId, status: PhotoStatus) -> Result<()> {
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE photo SET status = ?2 WHERE id = ?1",
                params![photo.0, status.as_str()],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("photo", photo.0));
        }
        Ok(())
    }

    fn set_taken_at(&self, photo: PhotoId, taken_at: Option<Timestamp>) -> Result<()> {
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE photo SET taken_at = ?2 WHERE id = ?1",
                params![photo.0, taken_at.map(|t| t.0)],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("photo", photo.0));
        }
        Ok(())
    }

    fn set_sensitivity(&self, photo: PhotoId, tier: SensitivityTier) -> Result<()> {
        let conn = self.lock();
        let changed = conn
            .execute(
                "UPDATE photo SET sensitivity_tier = ?2 WHERE id = ?1",
                params![photo.0, tier.as_str()],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            return Err(Error::not_found("photo", photo.0));
        }
        Ok(())
    }

    fn set_live_photo_pair(&self, photo: PhotoId, group: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE photo SET live_photo_pair_id = ?2 WHERE id = ?1",
            params![photo.0, group],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn best_in_group(&self, group: &str) -> Result<Option<PhotoId>> {
        let visible = self.visible("photo");
        let conn = self.lock();
        // Quality lives in a JSON column, so the ranking is done here rather
        // than in SQL: a burst is a handful of frames, and a JSON extract in
        // an ORDER BY would be both slower and harder to read.
        let mut stmt = conn
            .prepare(&format!(
                // Ordered, because the tie-break below depends on it: without
                // an ORDER BY, SQLite may hand back the frames in any order,
                // and a burst of equally good frames would get an arbitrary
                // (and unstable) keeper.
                // The visibility condition, because the keeper is the frame
                // that stands for the burst in the grid and in every tool
                // that mentions it. A frame from a sealed vault standing
                // there would be the vault showing through the one photo it
                // is not allowed to show (Design Law 6).
                "SELECT {PHOTO_COLS} FROM photo
                 WHERE live_photo_pair_id = ?1 AND status = 'active' AND {visible}
                 ORDER BY taken_at, id"
            ))
            .map_err(Error::storage)?;
        let rows = stmt.query_map([group], map_raw).map_err(Error::storage)?;
        let mut best: Option<(f32, PhotoId)> = None;
        for row in rows {
            let photo = raw_to_photo(row.map_err(Error::storage)?)?;
            let Some(quality) = photo.quality else {
                continue;
            };
            // Ties go to the earlier frame: when two are equally good, the one
            // the owner actually pressed the shutter for is the first.
            if best.map_or(true, |(score, _)| quality.score > score) {
                best = Some((quality.score, photo.id));
            }
        }
        Ok(best.map(|(_, id)| id))
    }

    fn photos_in_group(&self, group: &str) -> Result<Vec<PhotoId>> {
        let visible = self.visible("photo");
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                // The same conditions as `best_in_group`, for the same
                // reason: this list is both what the burst opens into and, by
                // its length, how big the burst says it is.
                &format!(
                    "SELECT id FROM photo
                     WHERE live_photo_pair_id = ?1 AND status = 'active' AND {visible}
                     ORDER BY taken_at, id"
                ),
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([group], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn get_location(&self, photo: PhotoId) -> Result<Option<Location>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT lat, lon, alt, geohash, place_name, admin_area, country, place_source
             FROM location WHERE photo_id = ?1",
            [photo.0],
            |r| {
                Ok(Location {
                    lat: r.get(0)?,
                    lon: r.get(1)?,
                    alt: r.get(2)?,
                    geohash: r.get(3)?,
                    place_name: r.get(4)?,
                    admin_area: r.get(5)?,
                    country: r.get(6)?,
                    place_source: r
                        .get::<_, Option<String>>(7)?
                        .as_deref()
                        .and_then(PlaceSource::parse),
                })
            },
        )
        .optional()
        .map_err(Error::storage)
    }

    fn list_exif(&self, photo: PhotoId) -> Result<Vec<ExifEntry>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT key, value FROM exif WHERE photo_id = ?1 ORDER BY key")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([photo.0], |r| {
                Ok(ExifEntry {
                    key: r.get(0)?,
                    value: r.get(1)?,
                })
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }
}

impl AlbumStore for SqliteStore {
    fn create_album(&self, new: &NewAlbum) -> Result<AlbumId> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO album (name, kind, rule_json, owner_identity) VALUES (?1, ?2, ?3, ?4)",
            params![
                &new.name,
                new.kind.as_str(),
                &new.rule_json,
                &new.owner_identity
            ],
        )
        .map_err(Error::storage)?;
        Ok(AlbumId(conn.last_insert_rowid()))
    }

    fn get_album(&self, id: AlbumId) -> Result<Option<Album>> {
        let conn = self.lock();
        let row = conn
            .query_row(
                "SELECT id, name, kind, rule_json, owner_identity FROM album WHERE id = ?1",
                [id.0],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(Error::storage)?;

        match row {
            None => Ok(None),
            Some((aid, name, kind, rule_json, owner_identity)) => Ok(Some(Album {
                id: AlbumId(aid),
                name,
                kind: AlbumKind::parse(&kind)?,
                rule_json,
                owner_identity,
            })),
        }
    }

    fn add_photo_to_album(
        &self,
        album: AlbumId,
        photo: PhotoId,
        added_by: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        // OR IGNORE makes re-adding idempotent; foreign-key violations still error.
        tx.execute(
            "INSERT OR IGNORE INTO album_photo (album_id, photo_id, added_by, added_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![album.0, photo.0, added_by, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        // Put into a space's album, a photo is back in the space, whoever
        // had taken it out.
        tx.execute(
            "DELETE FROM space_taken_out WHERE photo_id = ?1
               AND space_id IN (SELECT id FROM space WHERE album_id = ?2)",
            params![photo.0, album.0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(())
    }

    fn remove_photo_from_album(&self, album: AlbumId, photo: PhotoId) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "DELETE FROM album_photo WHERE album_id = ?1 AND photo_id = ?2",
                params![album.0, photo.0],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn album_photos(&self, album: AlbumId) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT photo_id FROM album_photo WHERE album_id = ?1 ORDER BY added_at, photo_id",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([album.0], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;

        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn list_albums(&self) -> Result<Vec<Album>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT id, name, kind, rule_json, owner_identity FROM album ORDER BY name")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, name, kind, rule_json, owner_identity) = r.map_err(Error::storage)?;
            out.push(Album {
                id: AlbumId(id),
                name,
                kind: AlbumKind::parse(&kind)?,
                rule_json,
                owner_identity,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod fts_tests {
    use super::build_fts_query;

    #[test]
    fn builds_and_sanitizes_queries() {
        assert_eq!(build_fts_query("beach"), "\"beach\"");
        assert_eq!(build_fts_query("red truck"), "\"red\" \"truck\"");
        assert_eq!(build_fts_query("EOS-R5"), "\"EOS\" \"R5\"");
        assert_eq!(build_fts_query("   "), "");
        assert_eq!(build_fts_query("!@#$"), "");
    }
}

/// Keeping the database file to its owner (see [`SqliteStore::open`]).
pub(crate) mod private {
    use std::path::Path;

    #[cfg(unix)]
    use tessera_core::Error;
    use tessera_core::Result;

    /// Whether `path` names a file at all, rather than SQLite's in-memory
    /// or URI forms.
    #[cfg(unix)]
    fn is_file(path: &Path) -> bool {
        let s = path.to_string_lossy();
        !(s.is_empty() || s == ":memory:" || s.starts_with("file:"))
    }

    /// Create the database file, empty, with owner-only permissions, so it
    /// is never readable by others even for the moment before the first
    /// write. An existing file is left to [`tighten`].
    #[cfg(unix)]
    pub(crate) fn create(path: &Path) -> Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        if !is_file(path) {
            return Ok(());
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
        {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(Error::Io(e)),
        }
    }

    /// Take group and other permissions off the database and its companion
    /// files, where they have any.
    #[cfg(unix)]
    pub(crate) fn tighten(path: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if !is_file(path) {
            return Ok(());
        }
        let name = path.as_os_str().to_owned();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = name.clone();
            file.push(suffix);
            let file = Path::new(&file);
            let Ok(meta) = std::fs::metadata(file) else {
                continue;
            };
            let mode = meta.permissions().mode();
            if mode & 0o077 != 0 {
                // Best effort: a file system without Unix permissions (a
                // FAT-formatted drive) cannot hold them, and the library
                // opens there all the same.
                let _ =
                    std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode & 0o700));
            }
        }
        Ok(())
    }

    #[cfg(not(unix))]
    pub(crate) fn create(_path: &Path) -> Result<()> {
        Ok(())
    }

    #[cfg(not(unix))]
    pub(crate) fn tighten(_path: &Path) -> Result<()> {
        Ok(())
    }
}

/// Give an encrypted database its key: the first thing done to it.
pub(crate) fn key(conn: &Connection, secret: &crate::library_key::LibrarySecret) -> Result<()> {
    let statement = zeroize::Zeroizing::new(format!(
        "PRAGMA key = \"{}\";",
        secret.database_key().as_str()
    ));
    conn.execute_batch(&statement).map_err(Error::storage)
}
