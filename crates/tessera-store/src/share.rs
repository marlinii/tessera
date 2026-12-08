//! SQLite implementation of [`ShareStore`]: peers, invites, shares,
//! contributions and the per-peer audit log (spec §9.2–§9.3) — and of
//! [`RelayStore`], the owner's record of what it keeps on a relay.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{
    AlbumId, ContentLevel, Error, MemoryLevel, NewShare, Peer, PeerAuditEntry, PeerId,
    PendingRemoval, Photo, PhotoId, RelayBlob, RelayCollection, RelayEpoch, RelayHolder,
    RelayManifest, RelayStore, Result, Role, Scope, ScopePerson, Selection, Share, ShareId,
    ShareStore, Space, SpaceId, Timestamp,
};

use crate::sqlite::SqliteStore;

const PEER_COLUMNS: &str = "id, endpoint, name, addr_hint, paired_at, relay_hint";
const SHARE_COLUMNS: &str =
    "id, name, scope, landing_album, peer_id, role, content, memory, created_at, revoked_at, agents, \
     space_id";
const SPACE_COLUMNS: &str =
    "id, album_id, content, memory, agents, created_at, closed_at, person_key";
const AUDIT_COLUMNS: &str = "id, peer_id, endpoint, request, share_id, allowed, detail, created_at";

fn map_peer(r: &Row<'_>) -> rusqlite::Result<Peer> {
    Ok(Peer {
        id: PeerId(r.get(0)?),
        endpoint: r.get(1)?,
        name: r.get(2)?,
        addr_hint: r.get(3)?,
        paired_at: Timestamp(r.get(4)?),
        relay_hint: r.get(5)?,
    })
}

/// A stored dial that does not parse is a corrupt row, not a default: a
/// share read as more generous than it was written is a leak.
fn corrupt(what: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("unknown {what}: {value}").into(),
    )
}

fn map_share(r: &Row<'_>) -> rusqlite::Result<Share> {
    let scope: String = r.get(2)?;
    let role: String = r.get(5)?;
    let content: String = r.get(6)?;
    let memory: String = r.get(7)?;
    Ok(Share {
        id: ShareId(r.get(0)?),
        name: r.get(1)?,
        // The same rule as the dials: a scope that does not parse is not
        // read as anything, least of all as more than was written.
        scope: serde_json::from_str(&scope).map_err(|_| corrupt("scope", &scope))?,
        landing: r.get::<_, Option<i64>>(3)?.map(AlbumId),
        peer: PeerId(r.get(4)?),
        role: Role::parse(&role).ok_or_else(|| corrupt("role", &role))?,
        content: ContentLevel::parse(&content).ok_or_else(|| corrupt("content level", &content))?,
        memory: MemoryLevel::parse(&memory).ok_or_else(|| corrupt("memory level", &memory))?,
        created_at: Timestamp(r.get(8)?),
        revoked_at: r.get::<_, Option<i64>>(9)?.map(Timestamp),
        agents: r.get(10)?,
        space: r.get::<_, Option<i64>>(11)?.map(SpaceId),
    })
}

fn map_space(r: &Row<'_>) -> rusqlite::Result<Space> {
    let content: String = r.get(2)?;
    let memory: String = r.get(3)?;
    Ok(Space {
        id: SpaceId(r.get(0)?),
        album: AlbumId(r.get(1)?),
        content: ContentLevel::parse(&content).ok_or_else(|| corrupt("content level", &content))?,
        memory: MemoryLevel::parse(&memory).ok_or_else(|| corrupt("memory level", &memory))?,
        agents: r.get(4)?,
        created_at: Timestamp(r.get(5)?),
        closed_at: r.get::<_, Option<i64>>(6)?.map(Timestamp),
        person: r.get(7)?,
    })
}

/// One selection as SQL over `photo p`: every condition it names, ANDed,
/// with its parameters appended to `args`. `taking_in` decides which tags
/// count — the owner's own to take a photo in, any to leave one out.
///
/// Each lookup is a correlated `EXISTS` on a key, never `IN (subquery)`:
/// `one` narrows the whole thing to a single photo, and then asking about
/// it costs a few index probes rather than building the album's or the
/// tag's whole set — which is what every fetch of a photo asks.
fn selection_sql(
    sel: &Selection,
    taking_in: bool,
    one: Option<PhotoId>,
    args: &mut Vec<rusqlite::types::Value>,
) -> String {
    use rusqlite::types::Value;
    let mut conds = Vec::new();
    if let Some(id) = one {
        args.push(Value::Integer(id.0));
        conds.push("p.id = ?".to_string());
    }
    if let Some(album) = sel.album {
        args.push(Value::Integer(album.0));
        conds.push(
            "EXISTS (SELECT 1 FROM album_photo ap WHERE ap.album_id = ? AND ap.photo_id = p.id)"
                .to_string(),
        );
    }
    if let Some(space) = sel.taken_out_of {
        args.push(Value::Integer(space.0));
        conds
            .push("p.id IN (SELECT t.photo_id FROM space_taken_out t WHERE t.space_id = ?)".into());
    }
    if let Some(vault) = sel.vault {
        args.push(Value::Integer(vault.0));
        conds.push("p.vault_id = ?".to_string());
    }
    if let Some(place) = &sel.place {
        // A town by its name, an area by its name or as the end of a longer
        // one: `Illinois` takes in `St. Clair County, Illinois`.
        let tail = format!(", {place}");
        for v in [place.clone(), place.clone(), tail.clone(), tail] {
            args.push(Value::Text(v));
        }
        conds.push(
            "EXISTS (SELECT 1 FROM location l
                      WHERE l.photo_id = p.id
                        AND (l.place_name = ? COLLATE NOCASE
                             OR l.admin_area = ? COLLATE NOCASE
                             OR substr(l.admin_area, -length(?)) = ? COLLATE NOCASE))"
                .to_string(),
        );
    }
    if let Some(from) = sel.taken_from {
        args.push(Value::Integer(from));
        conds.push("p.taken_at >= ?".to_string());
    }
    if let Some(to) = sel.taken_to {
        args.push(Value::Integer(to));
        conds.push("p.taken_at < ?".to_string());
    }
    if let Some(tag) = &sel.tag {
        args.push(Value::Text(tag.clone()));
        conds.push(if taking_in {
            "EXISTS (SELECT 1 FROM tag t WHERE t.photo_id = p.id AND t.tag = ? AND t.source = 'user')"
                .to_string()
        } else {
            "EXISTS (SELECT 1 FROM tag t WHERE t.photo_id = p.id AND t.tag = ?)".to_string()
        });
    }
    if let Some(folder) = &sel.folder {
        // A prefix compared as text, not LIKE: a folder's name may hold `%`
        // or `_`, and `/jobs/4` must not take in `/jobs/42`.
        let prefix = if folder.ends_with(['/', '\\']) {
            folder.clone()
        } else {
            format!("{folder}/")
        };
        args.push(Value::Text(prefix.clone()));
        args.push(Value::Text(prefix));
        conds.push("substr(p.file_path, 1, length(?)) = ?".to_string());
    }
    if let Some(key) = &sel.person {
        // The one condition read from the face layer (Design Law 7), and
        // read here only: which photos match, never what is in a face.
        //
        // Written as membership in one set — this person's photos, found
        // from their key once — not as a per-photo EXISTS: correlated, the
        // planner walked from the key to every one of their faces for every
        // photo in the library, 23 s at fifty thousand photos.
        let matches = |confirmed_only: bool| {
            format!(
                "p.id IN (SELECT f.photo_id FROM person_key k
                            JOIN face f ON f.cluster_id = k.cluster_id
                           WHERE k.key = ?{})",
                if confirmed_only {
                    " AND f.confirmed = 1"
                } else {
                    ""
                }
            )
        };
        if taking_in {
            // Only what the owner confirmed, unless they chose the
            // library's matches for this share. A key that is gone matches
            // nothing, so the share takes nobody in.
            args.push(Value::Text(key.clone()));
            conds.push(matches(!sel.unconfirmed));
        } else {
            // Fails closed: any match, confirmed or not; every photo the face
            // pass has not looked at yet, since it may show them; every
            // photo with a face found but not yet told apart — the pass
            // stores a batch's faces before it groups them, and until then
            // a face of theirs belongs to nobody; and, when the key is gone
            // — faces turned off — everything, because nothing can say who
            // is in what any more.
            args.push(Value::Text(key.clone()));
            args.push(Value::Text(key.clone()));
            conds.push(format!(
                "({} OR NOT EXISTS (SELECT 1 FROM face_scan s WHERE s.photo_id = p.id)
                    OR p.id IN (SELECT u.photo_id FROM face u WHERE u.cluster_id IS NULL)
                    OR NOT EXISTS (SELECT 1 FROM person_key k WHERE k.key = ?))",
                matches(false)
            ));
        }
    }
    if conds.len() == usize::from(one.is_some()) {
        // Unreachable through a normalised scope; selects nothing if not.
        return "SELECT p.id FROM photo p WHERE 0".to_string();
    }
    format!("SELECT p.id FROM photo p WHERE {}", conds.join(" AND "))
}

/// A scope as one query over photo ids, optionally narrowed to one photo.
fn scope_sql(
    scope: &Scope,
    one: Option<PhotoId>,
    cols: &str,
) -> (String, Vec<rusqlite::types::Value>) {
    let mut args = Vec::new();
    let union = |v: &[Selection], taking_in: bool, args: &mut Vec<rusqlite::types::Value>| {
        v.iter()
            .map(|s| selection_sql(s, taking_in, one, args))
            .collect::<Vec<_>>()
            .join(" UNION ")
    };
    let mut sql = format!("SELECT {cols} FROM photo q WHERE q.id IN (");
    if scope.include.is_empty() {
        sql.push_str("SELECT NULL WHERE 0");
    } else {
        sql.push_str(&union(&scope.include, true, &mut args));
    }
    sql.push(')');
    if !scope.exclude.is_empty() {
        sql.push_str(" AND q.id NOT IN (");
        sql.push_str(&union(&scope.exclude, false, &mut args));
        sql.push(')');
    }
    sql.push_str(" ORDER BY COALESCE(q.taken_at, q.imported_at), q.id");
    (sql, args)
}

fn map_audit(r: &Row<'_>) -> rusqlite::Result<PeerAuditEntry> {
    Ok(PeerAuditEntry {
        id: r.get(0)?,
        peer: r.get::<_, Option<i64>>(1)?.map(PeerId),
        endpoint: r.get(2)?,
        request: r.get(3)?,
        share: r.get::<_, Option<i64>>(4)?.map(ShareId),
        allowed: r.get(5)?,
        detail: r.get(6)?,
        created_at: Timestamp(r.get(7)?),
    })
}

impl SqliteStore {
    fn query_all<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(sql).map_err(Error::storage)?;
        let rows = stmt.query_map(params, map).map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }
}

impl ShareStore for SqliteStore {
    fn create_invite(&self, secret_hash: &str, expires_at: Timestamp) -> Result<()> {
        let conn = self.lock();
        // Expired invites are swept whenever a new one is made; nothing else
        // ever reads them.
        conn.execute(
            "DELETE FROM share_invite WHERE expires_at <= ?1",
            [Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        conn.execute(
            "INSERT INTO share_invite (secret_hash, expires_at) VALUES (?1, ?2)",
            params![secret_hash, expires_at.0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn redeem_invite(&self, secret_hash: &str, now: Timestamp) -> Result<bool> {
        let conn = self.lock();
        // Deleted whether or not it was still good: an expired invite that
        // someone tried is not one to leave lying around.
        let expires: Option<i64> = conn
            .query_row(
                "DELETE FROM share_invite WHERE secret_hash = ?1 RETURNING expires_at",
                [secret_hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(expires.is_some_and(|e| e > now.0))
    }

    fn pin_peer(&self, endpoint: &str, name: &str, addr_hint: Option<&str>) -> Result<PeerId> {
        let name = name.trim();
        let name = if name.is_empty() { "Unnamed hub" } else { name };
        let conn = self.lock();
        conn.query_row(
            "INSERT INTO peer (endpoint, name, addr_hint, paired_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (endpoint) DO UPDATE SET
               addr_hint = COALESCE(excluded.addr_hint, peer.addr_hint)
             RETURNING id",
            params![endpoint, name, addr_hint, Timestamp::now().0],
            |r| r.get(0),
        )
        .map(PeerId)
        .map_err(Error::storage)
    }

    fn peer_by_endpoint(&self, endpoint: &str) -> Result<Option<Peer>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {PEER_COLUMNS} FROM peer WHERE endpoint = ?1"),
            [endpoint],
            map_peer,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn get_peer(&self, id: PeerId) -> Result<Option<Peer>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {PEER_COLUMNS} FROM peer WHERE id = ?1"),
            [id.0],
            map_peer,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn list_peers(&self) -> Result<Vec<Peer>> {
        self.query_all(
            &format!("SELECT {PEER_COLUMNS} FROM peer ORDER BY name, id"),
            [],
            map_peer,
        )
    }

    fn unpair_peer(&self, id: PeerId) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "UPDATE share SET revoked_at = ?2 WHERE peer_id = ?1 AND revoked_at IS NULL",
            params![id.0, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        // The row stays while anything points at it — shares, contributions,
        // audit — so the history still says who; the key is what goes, and
        // with it every way that peer had of being recognised.
        let gone = tx
            .execute(
                "UPDATE peer SET endpoint = 'unpaired:' || id, addr_hint = NULL
                 WHERE id = ?1 AND endpoint NOT LIKE 'unpaired:%'",
                [id.0],
            )
            .map_err(Error::storage)?;
        // Whose hub it was is face-layer data about a pairing that is over.
        tx.execute("DELETE FROM peer_person WHERE peer_id = ?1", [id.0])
            .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(gone > 0)
    }

    fn create_share(&self, share: &NewShare) -> Result<ShareId> {
        if self
            .get_peer(share.peer)?
            .map_or(true, |p| p.endpoint.starts_with("unpaired:"))
        {
            return Err(Error::not_found("peer", share.peer.0));
        }
        let scope =
            serde_json::to_string(&share.scope).map_err(|e| Error::InvalidData(e.to_string()))?;
        let conn = self.lock();
        conn.execute(
            "INSERT INTO share
               (name, scope, landing_album, peer_id, role, content, memory, created_at, agents,
                space_id, keep_location)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                     coalesce((SELECT keep_location FROM space WHERE id = ?10), 0))",
            params![
                share.name,
                scope,
                share.landing.map(|a| a.0),
                share.peer.0,
                share.role.as_str(),
                share.content.as_str(),
                share.memory.as_str(),
                Timestamp::now().0,
                share.agents,
                share.space.map(|s| s.0)
            ],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::not_found("album", share.landing.map_or(0, |a| a.0))
            }
            other => Error::storage(other),
        })?;
        Ok(ShareId(conn.last_insert_rowid()))
    }

    fn scope_photos(&self, scope: &Scope) -> Result<Vec<Photo>> {
        // Whole rows in the one query: loading each photo after selecting
        // its id cost 0.4 s at 50,000 photos, and every live share is
        // counted each time the Sharing screen opens.
        let (sql, args) = scope_sql(scope, None, crate::sqlite::PHOTO_COLS);
        self.query_all(
            &sql,
            rusqlite::params_from_iter(args),
            crate::sqlite::map_raw,
        )?
        .into_iter()
        .map(crate::sqlite::raw_to_photo)
        .collect()
    }

    fn in_scope(&self, scope: &Scope, photo: PhotoId) -> Result<bool> {
        let (sql, args) = scope_sql(scope, Some(photo), "q.id");
        Ok(!self
            .query_all(&sql, rusqlite::params_from_iter(args), |r| {
                r.get::<_, i64>(0)
            })?
            .is_empty())
    }

    fn scope_person(&self, key: &str) -> Result<Option<ScopePerson>> {
        use rusqlite::OptionalExtension;
        let conn = self.lock();
        conn.query_row(
            "SELECT k.cluster_id, pe.display_name FROM person_key k
             LEFT JOIN person pe ON pe.cluster_id = k.cluster_id
             WHERE k.key = ?1",
            [key],
            |r| {
                Ok(ScopePerson {
                    cluster_id: r.get(0)?,
                    name: r.get(1)?,
                })
            },
        )
        .optional()
        .map_err(Error::storage)
    }

    fn get_share(&self, id: ShareId) -> Result<Option<Share>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {SHARE_COLUMNS} FROM share WHERE id = ?1"),
            [id.0],
            map_share,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn list_shares(&self) -> Result<Vec<Share>> {
        self.query_all(
            &format!("SELECT {SHARE_COLUMNS} FROM share ORDER BY id DESC"),
            [],
            map_share,
        )
    }

    fn shares_for_peer(&self, peer: PeerId) -> Result<Vec<Share>> {
        self.query_all(
            &format!(
                "SELECT {SHARE_COLUMNS} FROM share
                 WHERE peer_id = ?1 AND revoked_at IS NULL ORDER BY id"
            ),
            [peer.0],
            map_share,
        )
    }

    fn revoke_share(&self, id: ShareId) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE share SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id.0, Timestamp::now().0],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn set_share_agents(&self, id: ShareId, allowed: bool) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE share SET agents = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id.0, allowed],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn keeps_location(&self, id: ShareId) -> Result<bool> {
        let conn = self.lock();
        conn.query_row(
            "SELECT keep_location FROM share WHERE id = ?1",
            params![id.0],
            |r| r.get(0),
        )
        .optional()
        .map(|keep| keep.unwrap_or(false))
        .map_err(Error::storage)
    }

    fn set_keep_location(&self, id: ShareId, keep: bool) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE share SET keep_location = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id.0, keep],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn set_share_scope(
        &self,
        id: ShareId,
        name: &str,
        scope: &Scope,
        landing: Option<AlbumId>,
    ) -> Result<bool> {
        let scope = serde_json::to_string(scope).map_err(|e| Error::InvalidData(e.to_string()))?;
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE share SET name = ?2, scope = ?3, landing_album = ?4
                 WHERE id = ?1 AND revoked_at IS NULL AND space_id IS NULL",
                params![id.0, name, scope, landing.map(|a| a.0)],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn set_share_role(&self, id: ShareId, role: Role) -> Result<bool> {
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE share SET role = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id.0, role.as_str()],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn create_space(
        &self,
        album: AlbumId,
        person: Option<&str>,
        content: ContentLevel,
        memory: MemoryLevel,
        agents: bool,
    ) -> Result<SpaceId> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO space (album_id, content, memory, agents, created_at, person_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                album.0,
                content.as_str(),
                memory.as_str(),
                agents,
                Timestamp::now().0,
                person
            ],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
            {
                Error::InvalidData("that album is already a space".into())
            }
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::not_found("album", album.0)
            }
            other => Error::storage(other),
        })?;
        Ok(SpaceId(conn.last_insert_rowid()))
    }

    fn take_out_of_space(&self, space: SpaceId, photo: PhotoId) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO space_taken_out (space_id, photo_id, taken_at)
             VALUES (?1, ?2, ?3)",
            params![space.0, photo.0, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn get_space(&self, id: SpaceId) -> Result<Option<Space>> {
        let conn = self.lock();
        conn.query_row(
            &format!("SELECT {SPACE_COLUMNS} FROM space WHERE id = ?1"),
            [id.0],
            map_space,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn list_spaces(&self) -> Result<Vec<Space>> {
        self.query_all(
            &format!("SELECT {SPACE_COLUMNS} FROM space WHERE closed_at IS NULL ORDER BY id DESC"),
            [],
            map_space,
        )
    }

    fn close_space(&self, id: SpaceId) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let now = Timestamp::now().0;
        let n = tx
            .execute(
                "UPDATE space SET closed_at = ?2 WHERE id = ?1 AND closed_at IS NULL",
                params![id.0, now],
            )
            .map_err(Error::storage)?;
        tx.execute(
            "UPDATE share SET revoked_at = ?2 WHERE space_id = ?1 AND revoked_at IS NULL",
            params![id.0, now],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn set_space_agents(&self, id: SpaceId, allowed: bool) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let n = tx
            .execute(
                "UPDATE space SET agents = ?2 WHERE id = ?1 AND closed_at IS NULL",
                params![id.0, allowed],
            )
            .map_err(Error::storage)?;
        if n > 0 {
            tx.execute(
                "UPDATE share SET agents = ?2 WHERE space_id = ?1 AND revoked_at IS NULL",
                params![id.0, allowed],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn space_keeps_location(&self, id: SpaceId) -> Result<bool> {
        let conn = self.lock();
        conn.query_row(
            "SELECT keep_location FROM space WHERE id = ?1",
            params![id.0],
            |r| r.get(0),
        )
        .optional()
        .map(|keep| keep.unwrap_or(false))
        .map_err(Error::storage)
    }

    fn set_space_keep_location(&self, id: SpaceId, keep: bool) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let n = tx
            .execute(
                "UPDATE space SET keep_location = ?2 WHERE id = ?1 AND closed_at IS NULL",
                params![id.0, keep],
            )
            .map_err(Error::storage)?;
        if n > 0 {
            tx.execute(
                "UPDATE share SET keep_location = ?2 WHERE space_id = ?1 AND revoked_at IS NULL",
                params![id.0, keep],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn record_contribution(&self, photo: PhotoId, peer: PeerId, share: ShareId) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO contribution (photo_id, peer_id, share_id, received_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![photo.0, peer.0, share.0, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn contributed_by(&self, photo: PhotoId) -> Result<Option<PeerId>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT peer_id FROM contribution WHERE photo_id = ?1",
            [photo.0],
            |r| r.get(0),
        )
        .optional()
        .map(|p| p.map(PeerId))
        .map_err(Error::storage)
    }

    fn add_pending_removal(&self, peer: PeerId, share: i64, photo: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO pending_removal (peer_id, share, photo, asked_at, refused)
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![peer.0, share, photo, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn pending_removals(&self, peer: PeerId, share: i64) -> Result<Vec<PendingRemoval>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT share, photo, asked_at, refused FROM pending_removal
                 WHERE peer_id = ?1 AND share = ?2 ORDER BY asked_at, photo",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![peer.0, share], |r| {
                Ok(PendingRemoval {
                    share: r.get(0)?,
                    photo: r.get(1)?,
                    asked_at: Timestamp(r.get(2)?),
                    refused: r.get(3)?,
                })
            })
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }

    fn refuse_pending_removal(
        &self,
        peer: PeerId,
        share: i64,
        photo: &str,
        reason: &str,
    ) -> Result<bool> {
        let conn = self.lock();
        conn.execute(
            "UPDATE pending_removal SET refused = ?4
             WHERE peer_id = ?1 AND share = ?2 AND photo = ?3",
            params![peer.0, share, photo, reason],
        )
        .map(|n| n > 0)
        .map_err(Error::storage)
    }

    fn clear_pending_removal(&self, peer: PeerId, share: i64, photo: &str) -> Result<bool> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM pending_removal WHERE peer_id = ?1 AND share = ?2 AND photo = ?3",
            params![peer.0, share, photo],
        )
        .map(|n| n > 0)
        .map_err(Error::storage)
    }

    fn record_peer_audit(
        &self,
        peer: Option<PeerId>,
        endpoint: &str,
        request: &str,
        share: Option<ShareId>,
        allowed: bool,
        detail: &str,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO peer_audit
               (peer_id, endpoint, request, share_id, allowed, detail, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                peer.map(|p| p.0),
                endpoint,
                request,
                share.map(|s| s.0),
                allowed,
                detail,
                Timestamp::now().0
            ],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn peer_audit(&self, peer: PeerId, limit: usize) -> Result<Vec<PeerAuditEntry>> {
        self.query_all(
            &format!(
                "SELECT {AUDIT_COLUMNS} FROM peer_audit
                 WHERE peer_id = ?1 ORDER BY id DESC LIMIT ?2"
            ),
            params![peer.0, limit as i64],
            map_audit,
        )
    }

    fn recent_peer_audit(&self, limit: usize) -> Result<Vec<PeerAuditEntry>> {
        self.query_all(
            &format!("SELECT {AUDIT_COLUMNS} FROM peer_audit ORDER BY id DESC LIMIT ?1"),
            [limit as i64],
            map_audit,
        )
    }
}

fn map_collection(r: &Row<'_>) -> rusqlite::Result<RelayCollection> {
    Ok(RelayCollection {
        collection: r.get(0)?,
        queue: r.get(1)?,
        naming_key: r.get(2)?,
        epoch: r.get(3)?,
    })
}

const COLLECTION_COLUMNS: &str = "collection, queue, naming_key, epoch";

impl RelayStore for SqliteStore {
    fn relay_addr(&self) -> Result<Option<String>> {
        self.lock()
            .query_row(
                "SELECT value FROM library_meta WHERE key = 'relay_addr'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(Error::storage)
    }

    fn set_relay_addr(&self, addr: Option<&str>) -> Result<()> {
        let conn = self.lock();
        match addr.map(str::trim).filter(|a| !a.is_empty()) {
            Some(addr) => conn.execute(
                "INSERT OR REPLACE INTO library_meta (key, value) VALUES ('relay_addr', ?1)",
                [addr],
            ),
            None => conn.execute("DELETE FROM library_meta WHERE key = 'relay_addr'", []),
        }
        .map_err(Error::storage)?;
        Ok(())
    }

    fn set_peer_relay(&self, peer: PeerId, relay: Option<&str>) -> Result<()> {
        self.lock()
            .execute(
                "UPDATE peer SET relay_hint = ?2 WHERE id = ?1",
                params![peer.0, relay],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn relay_collections(&self) -> Result<Vec<RelayCollection>> {
        self.query_all(
            &format!("SELECT {COLLECTION_COLUMNS} FROM relay_collection ORDER BY collection"),
            [],
            map_collection,
        )
    }

    fn relay_collection(&self, collection: &str) -> Result<Option<RelayCollection>> {
        self.lock()
            .query_row(
                &format!("SELECT {COLLECTION_COLUMNS} FROM relay_collection WHERE collection = ?1"),
                [collection],
                map_collection,
            )
            .optional()
            .map_err(Error::storage)
    }

    fn start_relay_collection(
        &self,
        collection: &str,
        queue: &str,
        naming_key: &[u8],
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<RelayCollection> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_collection (collection, queue, naming_key, epoch) VALUES (?1, ?2, ?3, 1)",
            params![collection, queue, naming_key],
        )
        .map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_epoch (collection, epoch, preview_key, original_key, created_at)
             VALUES (?1, 1, ?2, ?3, ?4)",
            params![collection, preview_key, original_key, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(RelayCollection {
            collection: collection.to_string(),
            queue: queue.to_string(),
            naming_key: naming_key.to_vec(),
            epoch: 1,
        })
    }

    fn rotate_relay_collection(
        &self,
        collection: &str,
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<i64> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let epoch: i64 = tx
            .query_row(
                "UPDATE relay_collection SET epoch = epoch + 1 WHERE collection = ?1 RETURNING epoch",
                [collection],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_epoch (collection, epoch, preview_key, original_key, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                collection,
                epoch,
                preview_key,
                original_key,
                Timestamp::now().0
            ],
        )
        .map_err(Error::storage)?;
        tx.execute(
            "DELETE FROM relay_holder WHERE collection = ?1",
            [collection],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(epoch)
    }

    fn relay_epochs(&self, collection: &str) -> Result<Vec<RelayEpoch>> {
        self.query_all(
            "SELECT epoch, preview_key, original_key FROM relay_epoch
             WHERE collection = ?1 ORDER BY epoch",
            [collection],
            |r| {
                Ok(RelayEpoch {
                    epoch: r.get(0)?,
                    preview_key: r.get(1)?,
                    original_key: r.get(2)?,
                })
            },
        )
    }

    fn relay_holders(&self, collection: &str) -> Result<Vec<RelayHolder>> {
        self.query_all(
            "SELECT endpoint, content FROM relay_holder WHERE collection = ?1 ORDER BY endpoint",
            [collection],
            |r| {
                let content: String = r.get(1)?;
                Ok(RelayHolder {
                    endpoint: r.get(0)?,
                    content: ContentLevel::parse(&content)
                        .ok_or_else(|| corrupt("content level", &content))?,
                })
            },
        )
    }

    fn set_relay_holders(&self, collection: &str, holders: &[RelayHolder]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "DELETE FROM relay_holder WHERE collection = ?1",
            [collection],
        )
        .map_err(Error::storage)?;
        for h in holders {
            tx.execute(
                "INSERT INTO relay_holder (collection, endpoint, content) VALUES (?1, ?2, ?3)",
                params![collection, h.endpoint, h.content.as_str()],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }

    fn relay_blobs(&self, relay: &str, collection: &str) -> Result<Vec<RelayBlob>> {
        self.query_all(
            "SELECT name, epoch, digest, size FROM relay_blob WHERE relay = ?1 AND collection = ?2",
            params![relay, collection],
            |r| {
                Ok(RelayBlob {
                    name: r.get(0)?,
                    epoch: r.get(1)?,
                    digest: r.get(2)?,
                    size: r.get::<_, i64>(3)? as u64,
                })
            },
        )
    }

    fn record_relay_blob(&self, relay: &str, collection: &str, blob: &RelayBlob) -> Result<()> {
        self.lock()
            .execute(
                "INSERT OR REPLACE INTO relay_blob (relay, collection, name, epoch, digest, size)
                 VALUES (?6, ?1, ?2, ?3, ?4, ?5)",
                params![
                    collection,
                    blob.name,
                    blob.epoch,
                    blob.digest,
                    blob.size as i64,
                    relay
                ],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_blob(&self, relay: &str, collection: &str, name: &str) -> Result<()> {
        self.lock()
            .execute(
                "DELETE FROM relay_blob WHERE relay = ?3 AND collection = ?1 AND name = ?2",
                params![collection, name, relay],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_collection(&self, relay: &str, collection: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "DELETE FROM relay_blob WHERE relay = ?1 AND collection = ?2",
            params![relay, collection],
        )
        .map_err(Error::storage)?;
        // Its keys go only when no relay holds any of it any more: one that
        // was out of reach drops it, and forgets it, when next reached.
        let elsewhere: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM relay_blob WHERE collection = ?1)",
                [collection],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        if !elsewhere {
            for table in ["relay_holder", "relay_epoch", "relay_collection"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE collection = ?1"),
                    [collection],
                )
                .map_err(Error::storage)?;
            }
        }
        tx.commit().map_err(Error::storage)
    }

    fn relay_manifests(&self, relay: &str) -> Result<Vec<RelayManifest>> {
        self.query_all(
            "SELECT share_id, endpoint, digest FROM relay_manifest WHERE relay = ?1
             ORDER BY share_id",
            [relay],
            |r| {
                Ok(RelayManifest {
                    share: ShareId(r.get(0)?),
                    endpoint: r.get(1)?,
                    digest: r.get(2)?,
                })
            },
        )
    }

    fn record_relay_manifest(
        &self,
        relay: &str,
        share: ShareId,
        endpoint: &str,
        digest: &str,
    ) -> Result<()> {
        self.lock()
            .execute(
                "INSERT OR REPLACE INTO relay_manifest
                   (relay, share_id, endpoint, digest, published_at)
                 VALUES (?5, ?1, ?2, ?3, ?4)",
                params![share.0, endpoint, digest, Timestamp::now().0, relay],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_manifest(&self, relay: &str, share: ShareId) -> Result<()> {
        self.lock()
            .execute(
                "DELETE FROM relay_manifest WHERE relay = ?1 AND share_id = ?2",
                params![relay, share.0],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn adopt_relay_records(&self, relay: &str) -> Result<()> {
        let conn = self.lock();
        for table in ["relay_blob", "relay_manifest"] {
            conn.execute(
                &format!("UPDATE {table} SET relay = ?1 WHERE relay = ''"),
                [relay],
            )
            .map_err(Error::storage)?;
        }
        Ok(())
    }
}
