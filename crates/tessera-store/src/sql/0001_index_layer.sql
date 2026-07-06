-- Migration 0001 — INDEX layer (master spec §7.1)
-- The zero-AI, free/open (AGPL-3.0) standalone core schema: structured metadata,
-- EXIF, location, albums, devices, and full-text search. No embeddings/faces/facts
-- here — those live in the paid FACTS/BRAIN layers added in Phase 2.

CREATE TABLE photo (
    id                 INTEGER PRIMARY KEY,
    content_hash       BLOB    NOT NULL UNIQUE,           -- BLAKE3, exact-dedup identity
    phash              INTEGER,                           -- 64-bit perceptual hash (i64 bit-cast)
    file_path          TEXT    NOT NULL,
    taken_at           INTEGER,                           -- unix millis
    imported_at        INTEGER NOT NULL,                  -- unix millis
    width              INTEGER,
    height             INTEGER,
    mime               TEXT    NOT NULL,
    device_id          TEXT,
    live_photo_pair_id TEXT,
    quality_json       TEXT,
    sensitivity_tier   TEXT    NOT NULL DEFAULT 'personal',
    vaulted            INTEGER NOT NULL DEFAULT 0,
    status             TEXT    NOT NULL DEFAULT 'active'
);
CREATE INDEX idx_photo_taken_at ON photo (taken_at);
CREATE INDEX idx_photo_phash    ON photo (phash);

CREATE TABLE exif (
    photo_id INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    key      TEXT    NOT NULL,
    value    TEXT    NOT NULL
);
CREATE INDEX idx_exif_photo ON exif (photo_id);
CREATE INDEX idx_exif_key   ON exif (key);

CREATE TABLE location (
    photo_id   INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    lat        REAL,
    lon        REAL,
    alt        REAL,
    geohash    TEXT,
    place_name TEXT,
    admin_area TEXT,
    country    TEXT
);
CREATE INDEX idx_location_geohash ON location (geohash);

CREATE TABLE album (
    id             INTEGER PRIMARY KEY,
    name           TEXT NOT NULL,
    kind           TEXT NOT NULL DEFAULT 'manual',
    rule_json      TEXT,
    owner_identity TEXT
);

CREATE TABLE album_photo (
    album_id INTEGER NOT NULL REFERENCES album (id) ON DELETE CASCADE,
    photo_id INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    added_by TEXT,
    added_at INTEGER NOT NULL,
    PRIMARY KEY (album_id, photo_id)
);
CREATE INDEX idx_album_photo_photo ON album_photo (photo_id);

CREATE TABLE device (
    id        TEXT PRIMARY KEY,
    name      TEXT NOT NULL,
    pubkey    BLOB,
    kind      TEXT,
    last_seen INTEGER
);

-- Full-text search over indexed photo text (filename, place, EXIF values).
CREATE VIRTUAL TABLE photo_fts USING fts5 (photo_id UNINDEXED, body);
