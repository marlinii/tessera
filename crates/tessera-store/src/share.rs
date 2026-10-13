//! SQLite implementation of [`ShareStore`]: peers, invites, shares,
//! contributions and the per-peer audit log (spec §9.2–§9.3) — and of
//! [`RelayStore`], the owner's record of what it keeps on a relay.

use rusqlite::{params, OptionalExtension, Row};
use tessera_core::{
    AlbumId, ContentLevel, Error, MemoryLevel, Peer, PeerAuditEntry, PeerId, PhotoId, RelayBlob,
    RelayCollection, RelayEpoch, RelayHolder, RelayManifest, RelayStore, Result, Role, Share,
    ShareId, ShareStore, Timestamp,
};

use crate::sqlite::SqliteStore;

const PEER_COLUMNS: &str = "id, endpoint, name, addr_hint, paired_at, relay_hint";
const SHARE_COLUMNS: &str = "id, album_id, peer_id, role, content, memory, created_at, revoked_at";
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

fn map_collection(r: &Row<'_>) -> rusqlite::Result<RelayCollection> {
    Ok(RelayCollection {
        album: AlbumId(r.get(0)?),
        queue: r.get(1)?,
        naming_key: r.get(2)?,
        epoch: r.get(3)?,
    })
}

const COLLECTION_COLUMNS: &str = "album_id, queue, naming_key, epoch";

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
            &format!("SELECT {COLLECTION_COLUMNS} FROM relay_collection ORDER BY album_id"),
            [],
            map_collection,
        )
    }

    fn relay_collection(&self, album: AlbumId) -> Result<Option<RelayCollection>> {
        self.lock()
            .query_row(
                &format!("SELECT {COLLECTION_COLUMNS} FROM relay_collection WHERE album_id = ?1"),
                [album.0],
                map_collection,
            )
            .optional()
            .map_err(Error::storage)
    }

    fn start_relay_collection(
        &self,
        album: AlbumId,
        queue: &str,
        naming_key: &[u8],
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<RelayCollection> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_collection (album_id, queue, naming_key, epoch) VALUES (?1, ?2, ?3, 1)",
            params![album.0, queue, naming_key],
        )
        .map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_epoch (album_id, epoch, preview_key, original_key, created_at)
             VALUES (?1, 1, ?2, ?3, ?4)",
            params![album.0, preview_key, original_key, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(RelayCollection {
            album,
            queue: queue.to_string(),
            naming_key: naming_key.to_vec(),
            epoch: 1,
        })
    }

    fn rotate_relay_collection(
        &self,
        album: AlbumId,
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<i64> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let epoch: i64 = tx
            .query_row(
                "UPDATE relay_collection SET epoch = epoch + 1 WHERE album_id = ?1 RETURNING epoch",
                [album.0],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        tx.execute(
            "INSERT INTO relay_epoch (album_id, epoch, preview_key, original_key, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                album.0,
                epoch,
                preview_key,
                original_key,
                Timestamp::now().0
            ],
        )
        .map_err(Error::storage)?;
        tx.execute("DELETE FROM relay_holder WHERE album_id = ?1", [album.0])
            .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(epoch)
    }

    fn relay_epochs(&self, album: AlbumId) -> Result<Vec<RelayEpoch>> {
        self.query_all(
            "SELECT epoch, preview_key, original_key FROM relay_epoch
             WHERE album_id = ?1 ORDER BY epoch",
            [album.0],
            |r| {
                Ok(RelayEpoch {
                    epoch: r.get(0)?,
                    preview_key: r.get(1)?,
                    original_key: r.get(2)?,
                })
            },
        )
    }

    fn relay_holders(&self, album: AlbumId) -> Result<Vec<RelayHolder>> {
        self.query_all(
            "SELECT endpoint, content FROM relay_holder WHERE album_id = ?1 ORDER BY endpoint",
            [album.0],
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

    fn set_relay_holders(&self, album: AlbumId, holders: &[RelayHolder]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        tx.execute("DELETE FROM relay_holder WHERE album_id = ?1", [album.0])
            .map_err(Error::storage)?;
        for h in holders {
            tx.execute(
                "INSERT INTO relay_holder (album_id, endpoint, content) VALUES (?1, ?2, ?3)",
                params![album.0, h.endpoint, h.content.as_str()],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }

    fn relay_blobs(&self, album: AlbumId) -> Result<Vec<RelayBlob>> {
        self.query_all(
            "SELECT name, epoch, digest, size FROM relay_blob WHERE album_id = ?1",
            [album.0],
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

    fn record_relay_blob(&self, album: AlbumId, blob: &RelayBlob) -> Result<()> {
        self.lock()
            .execute(
                "INSERT OR REPLACE INTO relay_blob (album_id, name, epoch, digest, size)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    album.0,
                    blob.name,
                    blob.epoch,
                    blob.digest,
                    blob.size as i64
                ],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_blob(&self, album: AlbumId, name: &str) -> Result<()> {
        self.lock()
            .execute(
                "DELETE FROM relay_blob WHERE album_id = ?1 AND name = ?2",
                params![album.0, name],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_collection(&self, album: AlbumId) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        for table in [
            "relay_blob",
            "relay_holder",
            "relay_epoch",
            "relay_collection",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE album_id = ?1"),
                [album.0],
            )
            .map_err(Error::storage)?;
        }
        tx.commit().map_err(Error::storage)
    }

    fn relay_manifests(&self) -> Result<Vec<RelayManifest>> {
        self.query_all(
            "SELECT share_id, endpoint, digest FROM relay_manifest ORDER BY share_id",
            [],
            |r| {
                Ok(RelayManifest {
                    share: ShareId(r.get(0)?),
                    endpoint: r.get(1)?,
                    digest: r.get(2)?,
                })
            },
        )
    }

    fn record_relay_manifest(&self, share: ShareId, endpoint: &str, digest: &str) -> Result<()> {
        self.lock()
            .execute(
                "INSERT OR REPLACE INTO relay_manifest (share_id, endpoint, digest, published_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![share.0, endpoint, digest, Timestamp::now().0],
            )
            .map_err(Error::storage)?;
        Ok(())
    }

    fn forget_relay_manifest(&self, share: ShareId) -> Result<()> {
        self.lock()
            .execute("DELETE FROM relay_manifest WHERE share_id = ?1", [share.0])
            .map_err(Error::storage)?;
        Ok(())
    }
}
