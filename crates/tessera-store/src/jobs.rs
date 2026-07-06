//! SQLite implementation of the [`JobStore`] trait.

use rusqlite::{params, OptionalExtension};
use tessera_core::{Error, Job, JobId, JobState, JobStore, Result, Timestamp};

use crate::sqlite::SqliteStore;

impl JobStore for SqliteStore {
    fn enqueue(&self, kind: &str, payload: &str) -> Result<Option<JobId>> {
        let conn = self.lock();
        let now = Timestamp::now().0;
        // The partial unique index makes a duplicate active job a silent no-op.
        let changed = conn
            .execute(
                "INSERT OR IGNORE INTO job (kind, payload, state, attempts, created_at, updated_at)
                 VALUES (?1, ?2, 'pending', 0, ?3, ?3)",
                params![kind, payload, now],
            )
            .map_err(Error::storage)?;
        if changed == 0 {
            Ok(None)
        } else {
            Ok(Some(JobId(conn.last_insert_rowid())))
        }
    }

    fn enqueue_batch(&self, kind: &str, payloads: &[String]) -> Result<u64> {
        let mut conn = self.lock();
        let now = Timestamp::now().0;
        let tx = conn.transaction().map_err(Error::storage)?;
        let mut inserted = 0u64;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO job (kind, payload, state, attempts, created_at, updated_at)
                     VALUES (?1, ?2, 'pending', 0, ?3, ?3)",
                )
                .map_err(Error::storage)?;
            for payload in payloads {
                inserted += stmt
                    .execute(params![kind, payload, now])
                    .map_err(Error::storage)? as u64;
            }
        }
        tx.commit().map_err(Error::storage)?;
        Ok(inserted)
    }

    fn claim_next(&self, kind: &str) -> Result<Option<Job>> {
        let conn = self.lock();
        let now = Timestamp::now().0;
        let raw = conn
            .query_row(
                "UPDATE job SET state = 'running', attempts = attempts + 1, updated_at = ?2
                 WHERE id = (
                     SELECT id FROM job
                     WHERE kind = ?1 AND state = 'pending'
                     ORDER BY id LIMIT 1
                 )
                 RETURNING id, kind, payload, state, attempts, error",
                params![kind, now],
                map_job,
            )
            .optional()
            .map_err(Error::storage)?;
        raw.map(job_from_raw).transpose()
    }

    fn complete(&self, id: JobId) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE job SET state = 'done', error = NULL, updated_at = ?2 WHERE id = ?1",
            params![id.0, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn fail(&self, id: JobId, error: &str, requeue: bool) -> Result<()> {
        let conn = self.lock();
        let state = if requeue { "pending" } else { "failed" };
        conn.execute(
            "UPDATE job SET state = ?3, error = ?2, updated_at = ?4 WHERE id = ?1",
            params![id.0, error, state, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn requeue_stale_running(&self, kind: &str) -> Result<u64> {
        let conn = self.lock();
        let n = conn
            .execute(
                "UPDATE job SET state = 'pending', updated_at = ?2
                 WHERE kind = ?1 AND state = 'running'",
                params![kind, Timestamp::now().0],
            )
            .map_err(Error::storage)?;
        Ok(n as u64)
    }

    fn pending_count(&self, kind: &str) -> Result<u64> {
        let conn = self.lock();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM job WHERE kind = ?1 AND state = 'pending'",
                [kind],
                |r| r.get(0),
            )
            .map_err(Error::storage)?;
        Ok(n as u64)
    }
}

type RawJob = (i64, String, String, String, u32, Option<String>);

fn map_job(row: &rusqlite::Row) -> rusqlite::Result<RawJob> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

fn job_from_raw(raw: RawJob) -> Result<Job> {
    Ok(Job {
        id: JobId(raw.0),
        kind: raw.1,
        payload: raw.2,
        state: JobState::parse(&raw.3)?,
        attempts: raw.4,
        error: raw.5,
    })
}
