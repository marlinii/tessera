-- Migration 0002 — job queue (master spec §7.1 `job`)
-- Persistent, resumable background work. Phase 1 uses a single kind, 'ingest',
-- whose payload is an absolute file path.

CREATE TABLE job (
    id         INTEGER PRIMARY KEY,
    kind       TEXT    NOT NULL,
    payload    TEXT    NOT NULL,
    state      TEXT    NOT NULL DEFAULT 'pending',   -- pending | running | done | failed
    attempts   INTEGER NOT NULL DEFAULT 0,
    error      TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_job_claim ON job (kind, state, id);

-- At most one active (pending/running) job per (kind, payload) — cheap enqueue dedup.
CREATE UNIQUE INDEX idx_job_active ON job (kind, payload) WHERE state IN ('pending', 'running');
