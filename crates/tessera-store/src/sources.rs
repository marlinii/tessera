//! SQLite implementation of [`SourceStore`] — the watched-folder list.

use rusqlite::{params, Row};
use tessera_core::{Error, Result, SourceFolder, SourceStore, Timestamp};

use crate::sqlite::SqliteStore;

fn map_source(row: &Row) -> rusqlite::Result<SourceFolder> {
    Ok(SourceFolder {
        path: row.get(0)?,
        added_at: Timestamp(row.get(1)?),
        last_scanned_at: row.get::<_, Option<i64>>(2)?.map(Timestamp),
    })
}

impl SourceStore for SqliteStore {
    fn add_source(&self, path: &str) -> Result<()> {
        let path = path.trim();
        if path.is_empty() {
            return Err(Error::InvalidData("a watched folder needs a path".into()));
        }
        let conn = self.lock();
        // `OR IGNORE`, not `OR REPLACE`: re-adding a folder must not erase
        // when it was added or when it was last walked.
        conn.execute(
            "INSERT OR IGNORE INTO source_folder (path, added_at) VALUES (?1, ?2)",
            params![path, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn remove_source(&self, path: &str) -> Result<bool> {
        let conn = self.lock();
        let removed = conn
            .execute("DELETE FROM source_folder WHERE path = ?1", [path])
            .map_err(Error::storage)?;
        Ok(removed > 0)
    }

    fn list_sources(&self) -> Result<Vec<SourceFolder>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT path, added_at, last_scanned_at FROM source_folder
                 ORDER BY added_at, path",
            )
            .map_err(Error::storage)?;
        let rows = stmt.query_map([], map_source).map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn mark_scanned(&self, path: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE source_folder SET last_scanned_at = ?2 WHERE path = ?1",
            params![path, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }
}
