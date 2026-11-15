//! SQLite implementation of [`ReceiptStore`] — content receipts (spec §14.1).

use rusqlite::{params, OptionalExtension};
use tessera_core::receipt::{Receipt, ReceiptStore, Unreceipted};
use tessera_core::{ContentHash, Error, PhotoId, Result, Timestamp};

use crate::sqlite::SqliteStore;

const OWED: &str = "FROM photo p
     WHERE p.status = 'active'
       AND NOT EXISTS (SELECT 1 FROM receipt r WHERE r.photo_id = p.id)";

fn receipt(r: &rusqlite::Row<'_>) -> rusqlite::Result<Receipt> {
    Ok(Receipt {
        content_hash: r.get(0)?,
        received_at: Timestamp(r.get(1)?),
        hub: r.get(2)?,
        signature: r.get(3)?,
    })
}

impl ReceiptStore for SqliteStore {
    fn photos_needing_receipt(&self, limit: usize) -> Result<Vec<Unreceipted>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT p.id, p.content_hash, p.imported_at {OWED}
                 ORDER BY p.imported_at, p.id LIMIT ?1"
            ))
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, hash, at) = row.map_err(Error::storage)?;
            let hash: [u8; 32] = hash
                .try_into()
                .map_err(|_| Error::InvalidData("a content hash is 32 bytes".into()))?;
            out.push(Unreceipted {
                photo: PhotoId(id),
                content_hash: ContentHash::from_bytes(hash),
                imported_at: Timestamp(at),
            });
        }
        Ok(out)
    }

    fn count_needing_receipt(&self) -> Result<u64> {
        let conn = self.lock();
        conn.query_row(&format!("SELECT COUNT(*) {OWED}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .map(|n| n as u64)
        .map_err(Error::storage)
    }

    fn put_receipt(&self, photo: PhotoId, receipt: &Receipt) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO receipt (photo_id, content_hash, received_at, hub, signature)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                photo.0,
                receipt.content_hash,
                receipt.received_at.0,
                receipt.hub,
                receipt.signature
            ],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn get_receipt(&self, photo: PhotoId) -> Result<Option<Receipt>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT content_hash, received_at, hub, signature FROM receipt WHERE photo_id = ?1",
            [photo.0],
            receipt,
        )
        .optional()
        .map_err(Error::storage)
    }

    fn all_receipts(&self) -> Result<Vec<Receipt>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT content_hash, received_at, hub, signature FROM receipt
                 ORDER BY received_at, content_hash",
            )
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], receipt).map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Error::storage)
    }
}
