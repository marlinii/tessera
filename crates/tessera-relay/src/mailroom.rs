//! Where a relay keeps what hubs leave: one SQLite file.
//!
//! Every item belongs to a queue, and every queue to the hub key that owns
//! it. Sequence numbers only grow, and replacing an item gives it a new one,
//! so "what changed since I last looked" is one indexed range read.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// What another hub may do with a queue.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// List and fetch items.
    Read,
    /// Leave items, filed under its own key. Cannot read anything.
    Write,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
        }
    }
}

/// An item, as a list shows it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Item {
    /// Its key.
    pub key: String,
    /// When it was last written, in the relay's order.
    pub seq: i64,
    /// How many bytes.
    pub size: u64,
}

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS item (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    owner      TEXT NOT NULL,
    queue      TEXT NOT NULL,
    key        TEXT NOT NULL,
    body       BLOB NOT NULL,
    size       INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (owner, queue, key)
);
CREATE INDEX IF NOT EXISTS item_queue ON item (owner, queue, seq);
CREATE TABLE IF NOT EXISTS access (
    owner    TEXT NOT NULL,
    queue    TEXT NOT NULL,
    endpoint TEXT NOT NULL,
    access   TEXT NOT NULL,
    PRIMARY KEY (owner, queue, endpoint, access)
);
";

/// The relay's storage.
pub struct Mailroom {
    db: Mutex<Connection>,
}

impl std::fmt::Debug for Mailroom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mailroom").finish_non_exhaustive()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Mailroom {
    /// Open (or make) the file at `path`.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        Ok(Mailroom { db: Mutex::new(db) })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `endpoint` may `access` `owner`'s `queue`.
    /// Whether `endpoint` keeps a queue here or is let into one.
    pub fn mentions(&self, endpoint: &str) -> rusqlite::Result<bool> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM item WHERE owner = ?1)
                 OR EXISTS (SELECT 1 FROM access WHERE owner = ?1 OR endpoint = ?1)",
            [endpoint],
            |r| r.get(0),
        )
    }

    pub fn allowed(
        &self,
        owner: &str,
        queue: &str,
        endpoint: &str,
        access: Access,
    ) -> rusqlite::Result<bool> {
        self.db()
            .query_row(
                "SELECT 1 FROM access WHERE owner = ?1 AND queue = ?2 AND endpoint = ?3 AND access = ?4",
                params![owner, queue, endpoint, access.as_str()],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
    }

    /// Store an item, replacing one under the same key. Returns its sequence
    /// number.
    pub fn put(&self, owner: &str, queue: &str, key: &str, body: &[u8]) -> rusqlite::Result<i64> {
        let db = self.db();
        db.execute(
            "INSERT OR REPLACE INTO item (owner, queue, key, body, size, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![owner, queue, key, body, body.len() as i64, now()],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// Items newer than `after`, oldest first.
    pub fn list(&self, owner: &str, queue: &str, after: i64) -> rusqlite::Result<Vec<Item>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT key, seq, size FROM item WHERE owner = ?1 AND queue = ?2 AND seq > ?3 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![owner, queue, after], |r| {
            Ok(Item {
                key: r.get(0)?,
                seq: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
            })
        })?;
        rows.collect()
    }

    /// One item's bytes.
    pub fn get(&self, owner: &str, queue: &str, key: &str) -> rusqlite::Result<Option<Vec<u8>>> {
        self.db()
            .query_row(
                "SELECT body FROM item WHERE owner = ?1 AND queue = ?2 AND key = ?3",
                params![owner, queue, key],
                |r| r.get(0),
            )
            .optional()
    }

    /// Remove one item. Whether there was one.
    pub fn delete(&self, owner: &str, queue: &str, key: &str) -> rusqlite::Result<bool> {
        Ok(self.db().execute(
            "DELETE FROM item WHERE owner = ?1 AND queue = ?2 AND key = ?3",
            params![owner, queue, key],
        )? > 0)
    }

    /// Let `endpoint` `access` a queue.
    pub fn allow(
        &self,
        owner: &str,
        queue: &str,
        endpoint: &str,
        access: Access,
    ) -> rusqlite::Result<()> {
        self.db().execute(
            "INSERT OR IGNORE INTO access (owner, queue, endpoint, access) VALUES (?1, ?2, ?3, ?4)",
            params![owner, queue, endpoint, access.as_str()],
        )?;
        Ok(())
    }

    /// Take back everything `endpoint` may do with a queue.
    pub fn deny(&self, owner: &str, queue: &str, endpoint: &str) -> rusqlite::Result<()> {
        self.db().execute(
            "DELETE FROM access WHERE owner = ?1 AND queue = ?2 AND endpoint = ?3",
            params![owner, queue, endpoint],
        )?;
        Ok(())
    }

    /// Remove a queue: its items and everyone's access. How many items went.
    pub fn drop_queue(&self, owner: &str, queue: &str) -> rusqlite::Result<u64> {
        let db = self.db();
        db.execute(
            "DELETE FROM access WHERE owner = ?1 AND queue = ?2",
            params![owner, queue],
        )?;
        Ok(db.execute(
            "DELETE FROM item WHERE owner = ?1 AND queue = ?2",
            params![owner, queue],
        )? as u64)
    }

    /// Bytes stored in all of `owner`'s queues.
    pub fn usage(&self, owner: &str) -> rusqlite::Result<u64> {
        self.db()
            .query_row(
                "SELECT COALESCE(SUM(size), 0) FROM item WHERE owner = ?1",
                params![owner],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u64)
    }

    /// Bytes one item takes now (0 when there is none).
    pub fn size_of(&self, owner: &str, queue: &str, key: &str) -> rusqlite::Result<u64> {
        self.db()
            .query_row(
                "SELECT size FROM item WHERE owner = ?1 AND queue = ?2 AND key = ?3",
                params![owner, queue, key],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map(|n| n.unwrap_or(0) as u64)
    }
}
