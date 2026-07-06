//! Background job queue types (spec §7.1 `job`) enabling resumable ingestion.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Row identity of a job.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct JobId(pub i64);

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Lifecycle state of a job.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    /// Waiting to be claimed.
    #[default]
    Pending,
    /// Claimed and in progress.
    Running,
    /// Completed successfully.
    Done,
    /// Terminally failed (see [`Job::error`]).
    Failed,
}

impl JobState {
    /// The stable string form stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            other => return Err(Error::InvalidData(format!("unknown job state: {other}"))),
        })
    }
}

/// A unit of deferred work. In Phase 1 the only kind is `"ingest"`, whose payload
/// is an absolute file path.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Job {
    /// Row identity.
    pub id: JobId,
    /// Job kind discriminator.
    pub kind: String,
    /// Opaque payload (e.g. a file path).
    pub payload: String,
    /// Current lifecycle state.
    pub state: JobState,
    /// Number of times the job has been claimed.
    pub attempts: u32,
    /// Last error message, if the job failed.
    pub error: Option<String>,
}

/// A persistent, resumable job queue (spec §5, §7.1).
pub trait JobStore {
    /// Enqueue a job. Returns `None` if an identical `(kind, payload)` job is already
    /// pending or running (dedup), otherwise the new job's id.
    fn enqueue(&self, kind: &str, payload: &str) -> Result<Option<JobId>>;

    /// Enqueue many jobs in a single transaction (fast bulk enqueue for large scans).
    /// Returns the number newly enqueued; duplicates of active payloads are skipped.
    fn enqueue_batch(&self, kind: &str, payloads: &[String]) -> Result<u64>;

    /// Atomically claim the next pending job of `kind` (pending → running), if any.
    fn claim_next(&self, kind: &str) -> Result<Option<Job>>;

    /// Mark a job completed.
    fn complete(&self, id: JobId) -> Result<()>;

    /// Mark a job failed. When `requeue`, it returns to pending; otherwise it is terminal.
    fn fail(&self, id: JobId, error: &str, requeue: bool) -> Result<()>;

    /// Reset jobs stuck in `running` (e.g. from a crash) back to pending; returns the count.
    fn requeue_stale_running(&self, kind: &str) -> Result<u64>;

    /// Number of pending jobs of `kind`.
    fn pending_count(&self, kind: &str) -> Result<u64>;
}
