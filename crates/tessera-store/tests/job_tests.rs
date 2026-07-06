//! Integration tests for the persistent job queue.

use tessera_core::{JobState, JobStore};
use tessera_store::SqliteStore;

#[test]
fn enqueue_dedups_active_jobs() {
    let s = SqliteStore::open_in_memory().unwrap();
    assert!(s.enqueue("ingest", "/x/a.jpg").unwrap().is_some());
    // The same active payload is deduped.
    assert!(s.enqueue("ingest", "/x/a.jpg").unwrap().is_none());
    assert_eq!(s.pending_count("ingest").unwrap(), 1);
    // A different payload enqueues.
    assert!(s.enqueue("ingest", "/x/b.jpg").unwrap().is_some());
    assert_eq!(s.pending_count("ingest").unwrap(), 2);
}

#[test]
fn claim_complete_and_fail_flow() {
    let s = SqliteStore::open_in_memory().unwrap();
    s.enqueue("ingest", "/x/a.jpg").unwrap();
    s.enqueue("ingest", "/x/b.jpg").unwrap();

    let j1 = s.claim_next("ingest").unwrap().expect("a job");
    assert_eq!(j1.state, JobState::Running);
    assert_eq!(j1.attempts, 1);
    assert_eq!(s.pending_count("ingest").unwrap(), 1);
    s.complete(j1.id).unwrap();

    let j2 = s.claim_next("ingest").unwrap().expect("second job");
    // Fail with requeue → back to pending, and it can be claimed again.
    s.fail(j2.id, "boom", true).unwrap();
    assert_eq!(s.pending_count("ingest").unwrap(), 1);
    let j2b = s.claim_next("ingest").unwrap().expect("requeued job");
    assert_eq!(j2b.id, j2.id);
    assert_eq!(j2b.attempts, 2);

    // Fail terminally → gone from the queue.
    s.fail(j2b.id, "boom again", false).unwrap();
    assert_eq!(s.pending_count("ingest").unwrap(), 0);
    assert!(s.claim_next("ingest").unwrap().is_none());
}

#[test]
fn requeue_stale_running_recovers_crashed_jobs() {
    let s = SqliteStore::open_in_memory().unwrap();
    s.enqueue("ingest", "/x/a.jpg").unwrap();

    let j = s.claim_next("ingest").unwrap().unwrap();
    assert_eq!(j.state, JobState::Running);
    assert_eq!(s.pending_count("ingest").unwrap(), 0);

    // Simulate a crash: the job is stuck `running`. Recovery returns it to pending.
    assert_eq!(s.requeue_stale_running("ingest").unwrap(), 1);
    assert_eq!(s.pending_count("ingest").unwrap(), 1);
}
