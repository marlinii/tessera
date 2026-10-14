//! Vaults: making them, opening them, filling them, sharing them (spec §9.1).
//!
//! The lock state lives in two places on purpose. In memory, because every
//! view asks whether a photo can be seen and that question must be cheap; and
//! on disk only for a vault the owner said should *not* re-seal itself, so
//! that a restart is always a way out of having left one open.

use std::collections::HashSet;

use rusqlite::{params, OptionalExtension};
use tessera_core::{
    Error, Photo, PhotoId, PhotoStore, Result, Timestamp, Vault, VaultContents, VaultId, VaultStore,
};

use crate::sqlite::SqliteStore;

fn map_vault(row: &rusqlite::Row) -> rusqlite::Result<Vault> {
    Ok(Vault {
        id: VaultId(row.get(0)?),
        name: row.get(1)?,
        created_at: Timestamp(row.get(2)?),
        relock_on_restart: row.get::<_, i64>(3)? != 0,
        unlocked: false, // filled in by the caller from the session's set
    })
}

impl VaultStore for SqliteStore {
    fn create_vault(&self, name: &str) -> Result<VaultId> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidData("a vault needs a name".into()));
        }
        let conn = self.lock();
        conn.execute(
            "INSERT INTO vault (name, created_at, relock_on_restart, unlocked)
             VALUES (?1, ?2, 1, 0)",
            params![name, Timestamp::now().0],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Error::InvalidData(format!("a vault called “{name}” already exists"))
            }
            other => Error::storage(other),
        })?;
        Ok(VaultId(conn.last_insert_rowid()))
    }

    fn list_vaults(&self) -> Result<Vec<Vault>> {
        let open = self.open_vaults();
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, created_at, relock_on_restart FROM vault
                 ORDER BY created_at, id",
            )
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], map_vault).map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let mut v = r.map_err(Error::storage)?;
            v.unlocked = open.contains(&v.id.0);
            out.push(v);
        }
        Ok(out)
    }

    fn get_vault(&self, id: VaultId) -> Result<Option<Vault>> {
        let open = self.open_vaults();
        let conn = self.lock();
        let found = conn
            .query_row(
                "SELECT id, name, created_at, relock_on_restart FROM vault WHERE id = ?1",
                [id.0],
                map_vault,
            )
            .optional()
            .map_err(Error::storage)?;
        Ok(found.map(|mut v| {
            v.unlocked = open.contains(&v.id.0);
            v
        }))
    }

    fn rename_vault(&self, id: VaultId, name: &str) -> Result<bool> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidData("a vault needs a name".into()));
        }
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE vault SET name = ?2 WHERE id = ?1",
                params![id.0, name],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    Error::InvalidData(format!("a vault called “{name}” already exists"))
                }
                other => Error::storage(other),
            })?;
        Ok(n > 0)
    }

    fn set_relock_on_restart(&self, id: VaultId, relock: bool) -> Result<bool> {
        let open = self.open_vaults().contains(&id.0);
        let conn = self.lock();
        // A vault that re-seals itself keeps no opinion about being open, so
        // that turning the setting off later cannot resurrect a stale one.
        let n = conn
            .execute(
                "UPDATE vault SET relock_on_restart = ?2, unlocked = ?3 WHERE id = ?1",
                params![id.0, relock as i64, (!relock && open) as i64],
            )
            .map_err(Error::storage)?;
        Ok(n > 0)
    }

    fn delete_vault(&self, id: VaultId, contents: VaultContents) -> Result<u64> {
        if let VaultContents::MoveTo { vault } = contents {
            if vault == id {
                return Err(Error::InvalidData(
                    "a vault cannot be moved into itself".into(),
                ));
            }
            if self.get_vault(vault)?.is_none() {
                return Err(Error::not_found("vault", vault));
            }
        }
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(Error::storage)?;
        let touched = match contents {
            VaultContents::Release => tx
                .execute(
                    "UPDATE photo SET vault_id = NULL WHERE vault_id = ?1",
                    [id.0],
                )
                .map_err(Error::storage)?,
            VaultContents::MoveTo { vault } => tx
                .execute(
                    "UPDATE photo SET vault_id = ?2 WHERE vault_id = ?1",
                    params![id.0, vault.0],
                )
                .map_err(Error::storage)?,
            VaultContents::Forget => {
                // The rows go; the files on disk are not touched. Everything
                // derived from a photo cascades from `photo`, except the
                // full-text index, which is keyed by rowid and has to be told.
                let ids: Vec<i64> = {
                    let mut stmt = tx
                        .prepare("SELECT id FROM photo WHERE vault_id = ?1")
                        .map_err(Error::storage)?;
                    let rows = stmt
                        .query_map([id.0], |r| r.get::<_, i64>(0))
                        .map_err(Error::storage)?;
                    let mut v = Vec::new();
                    for r in rows {
                        v.push(r.map_err(Error::storage)?);
                    }
                    v
                };
                for photo in &ids {
                    tx.execute("DELETE FROM photo_fts WHERE rowid = ?1", [photo])
                        .map_err(Error::storage)?;
                }
                tx.execute("DELETE FROM photo WHERE vault_id = ?1", [id.0])
                    .map_err(Error::storage)?
            }
        };
        tx.execute("DELETE FROM vault WHERE id = ?1", [id.0])
            .map_err(Error::storage)?;
        // An agent's grant into this vault goes with it. Left behind, it
        // would be waiting for whatever vault is next given this id — and a
        // grant the owner never made for that vault is a leak. Nor does it
        // follow the photos to a vault they are moved into: the owner granted
        // a vault, not its contents.
        tx.execute(
            "DELETE FROM mcp_grant WHERE tool = ?1",
            [tessera_core::vault_grant(id)],
        )
        .map_err(Error::storage)?;
        // So does every share that reaches into it, for the same reason and
        // one more: the photos may have moved to another vault, or back into
        // the library, and the owner shared a vault — not wherever its
        // photos went next. Revoked, not deleted, so the audit still says
        // what was once given.
        tx.execute(
            "UPDATE share SET revoked_at = ?2
              WHERE revoked_at IS NULL
                AND EXISTS (SELECT 1 FROM json_each(share.scope, '$.include') sel
                             WHERE json_extract(sel.value, '$.vault') = ?1)",
            params![id.0, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        drop(conn);
        self.set_open_vaults(|open| {
            open.remove(&id.0);
        });
        Ok(touched as u64)
    }

    fn put_in_vault(&self, photo: PhotoId, vault: Option<VaultId>) -> Result<()> {
        if let Some(v) = vault {
            if self.get_vault(v)?.is_none() {
                return Err(Error::not_found("vault", v));
            }
        }
        let conn = self.lock();
        conn.execute(
            "UPDATE photo SET vault_id = ?2 WHERE id = ?1",
            params![photo.0, vault.map(|v| v.0)],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn vault_photos(&self, id: VaultId) -> Result<Vec<PhotoId>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id FROM photo
                 WHERE vault_id = ?1 AND status = 'active'
                 ORDER BY COALESCE(taken_at, imported_at) DESC, id DESC",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([id.0], |r| r.get::<_, i64>(0))
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(PhotoId(r.map_err(Error::storage)?));
        }
        Ok(out)
    }

    fn vault_photo_count(&self, id: VaultId) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(
            "SELECT COUNT(*) FROM photo WHERE vault_id = ?1 AND status = 'active'",
            [id.0],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn unlock_vault(&self, id: VaultId) -> Result<bool> {
        let Some(vault) = self.get_vault(id)? else {
            return Ok(false);
        };
        self.set_open_vaults(|open| {
            open.insert(id.0);
        });
        if !vault.relock_on_restart {
            let conn = self.lock();
            conn.execute("UPDATE vault SET unlocked = 1 WHERE id = ?1", [id.0])
                .map_err(Error::storage)?;
        }
        Ok(true)
    }

    fn lock_vault(&self, id: VaultId) -> Result<bool> {
        if self.get_vault(id)?.is_none() {
            return Ok(false);
        }
        self.set_open_vaults(|open| {
            open.remove(&id.0);
        });
        let conn = self.lock();
        conn.execute("UPDATE vault SET unlocked = 0 WHERE id = ?1", [id.0])
            .map_err(Error::storage)?;
        Ok(true)
    }

    fn lock_all_vaults(&self) -> Result<()> {
        self.set_open_vaults(HashSet::clear);
        let conn = self.lock();
        conn.execute("UPDATE vault SET unlocked = 0", [])
            .map_err(Error::storage)?;
        Ok(())
    }

    fn unlocked_vaults(&self) -> Result<Vec<VaultId>> {
        let mut out: Vec<VaultId> = self.open_vaults().into_iter().map(VaultId).collect();
        out.sort_by_key(|v| v.0);
        Ok(out)
    }

    /// Answered from the session's set rather than the database, because this
    /// is asked once per photo on every view that draws one.
    fn can_see(&self, photo: &Photo) -> Result<bool> {
        Ok(match photo.vault {
            None => true,
            Some(v) => self.open_vaults().contains(&v.0),
        })
    }

    fn get_visible_photo(&self, id: PhotoId) -> Result<Option<Photo>> {
        let Some(photo) = self.get_photo(id)? else {
            return Ok(None);
        };
        Ok(self.can_see(&photo)?.then_some(photo))
    }
}
