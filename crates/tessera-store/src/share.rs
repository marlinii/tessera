//! SQLite implementation of [`ShareStore`]: peers, invites, shares,
//! contributions and the per-peer audit log (spec §9.2–§9.3).

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{
    AlbumId, ContentLevel, Error, MemoryLevel, Peer, PeerAuditEntry, PeerId, PhotoId, Result, Role,
    Share, ShareId, ShareStore, Timestamp,
};

use crate::sqlite::SqliteStore;

const PEER_COLUMNS: &str = "id, endpoint, name, addr_hint, paired_at";
const SHARE_COLUMNS: &str = "id, album_id, peer_id, role, content, memory, created_at, revoked_at";
const AUDIT_COLUMNS: &str = "id, peer_id, endpoint, request, share_id, allowed, detail, created_at";

fn map_peer(r: &Row<'_>) -> rusqlite::Result<Peer> {
    Ok(Peer {
        id: PeerId(r.get(0)?),
        endpoint: r.get(1)?,
        name: r.get(2)?,
        addr_hint: r.get(3)?,
        paired_at: Timestamp(r.get(4)?),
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
    let role: String = r.get(3)?;
    let content: String = r.get(4)?;
    let memory: String = r.get(5)?;
    Ok(Share {
        id: ShareId(r.get(0)?),
        album: AlbumId(r.get(1)?),
        peer: PeerId(r.get(2)?),
        role: Role::parse(&role).ok_or_else(|| corrupt("role", &role))?,
        content: ContentLevel::parse(&content).ok_or_else(|| corrupt("content level", &content))?,
        memory: MemoryLevel::parse(&memory).ok_or_else(|| corrupt("memory level", &memory))?,
        created_at: Timestamp(r.get(6)?),
        revoked_at: r.get::<_, Option<i64>>(7)?.map(Timestamp),
    })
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
        tx.commit().map_err(Error::storage)?;
        Ok(gone > 0)
    }

    fn create_share(
        &self,
        album: AlbumId,
        peer: PeerId,
        role: Role,
        content: ContentLevel,
        memory: MemoryLevel,
    ) -> Result<ShareId> {
        if self
            .get_peer(peer)?
            .map_or(true, |p| p.endpoint.starts_with("unpaired:"))
        {
            return Err(Error::not_found("peer", peer.0));
        }
        let conn = self.lock();
        conn.execute(
            "INSERT INTO share (album_id, peer_id, role, content, memory, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                album.0,
                peer.0,
                role.as_str(),
                content.as_str(),
                memory.as_str(),
                Timestamp::now().0
            ],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::not_found("album", album.0)
            }
            other => Error::storage(other),
        })?;
        Ok(ShareId(conn.last_insert_rowid()))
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
