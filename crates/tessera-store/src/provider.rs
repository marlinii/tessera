//! SQLite implementation of [`ProviderStore`] — who did each pass's work.

use rusqlite::OptionalExtension;
use tessera_core::{Error, Pass, ProviderStore, Result};

use crate::carry;
use crate::sqlite::SqliteStore;

/// The facts a pass produced, and the markers that say it is done.
///
/// Deleting both is what makes the pass offer those photos again. Only
/// derived rows appear here: a user's own tags are their words, not the
/// detector's, and survive every provider there will ever be.
///
/// Faces are the exception that is neither: the detector's groupings go,
/// but what the owner made of the faces — names, confirmations, "not
/// them" — is carried onto the faces the new detector finds in the same
/// places (`carry`). Unless the earlier faces were a stand-in's and the
/// new ones will not be — a stand-in's boxes are not anyone's face: then
/// everything goes.
fn statements(pass: Pass, from: Option<&str>, to: &str) -> Vec<String> {
    let fixed = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
    match pass {
        Pass::Text => fixed(&["DELETE FROM ocr_text", "DELETE FROM ocr_scan"]),
        Pass::Objects => fixed(&[
            "DELETE FROM tag WHERE source = 'ai'",
            "DELETE FROM object_scan",
        ]),
        Pass::Appearance => fixed(&["DELETE FROM appearance", "DELETE FROM photo_color"]),
        Pass::Faces if from.is_some_and(carry::is_stand_in) && !carry::is_stand_in(to) => {
            fixed(carry::FACES_WIPED)
        }
        Pass::Faces => carry::faces_again().to_vec(),
    }
}

/// How many photos this pass currently considers done — what a change costs.
fn done_count(conn: &rusqlite::Connection, pass: Pass) -> Result<u64> {
    let sql = match pass {
        Pass::Text => "SELECT COUNT(*) FROM ocr_scan",
        Pass::Objects => "SELECT COUNT(*) FROM object_scan",
        Pass::Appearance => "SELECT COUNT(*) FROM appearance",
        Pass::Faces => "SELECT COUNT(*) FROM face_scan",
    };
    conn.query_row(sql, [], |r| r.get::<_, i64>(0))
        .map(|n| n as u64)
        .map_err(Error::storage)
}

fn key(pass: Pass) -> String {
    format!("provider:{}", pass.as_str())
}

impl ProviderStore for SqliteStore {
    fn pass_provider(&self, pass: Pass) -> Result<Option<String>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT value FROM library_meta WHERE key = ?1",
            [key(pass)],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(Error::storage)
    }

    fn adopt_provider(&self, pass: Pass, provider: &str) -> Result<u64> {
        let mut conn = self.lock();
        let recorded: Option<String> = conn
            .query_row(
                "SELECT value FROM library_meta WHERE key = ?1",
                [key(pass)],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(Error::storage)?;
        if recorded.as_deref() == Some(provider) {
            return Ok(0);
        }

        // A fresh library has nothing to redo, so this costs nothing there.
        // An existing one pays a single pass, once, for the privilege of
        // knowing where its facts came from.
        let reopened = done_count(&conn, pass)?;
        let tx = conn.transaction().map_err(Error::storage)?;
        for statement in statements(pass, recorded.as_deref(), provider) {
            tx.execute(&statement, []).map_err(Error::storage)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![key(pass), provider],
        )
        .map_err(Error::storage)?;
        tx.commit().map_err(Error::storage)?;
        Ok(reopened)
    }
}
