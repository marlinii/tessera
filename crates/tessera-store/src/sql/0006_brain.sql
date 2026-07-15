-- Migration 0006 — BRAIN layer (spec §7.1, Pass 4 cross-photo inference)
-- The derived knowledge graph: entities, appearances, relationships, events,
-- and Tier-1 rollups. Pass 4 regenerates entity/entity_appearance/event/rollup
-- wholesale; `correction` is user signal (Design Law 10) and is never cleared.
-- `relationship` and `correction` are schema-complete now, populated when
-- people (faces, opt-in) and the corrections loop land.

CREATE TABLE entity (
    id               INTEGER PRIMARY KEY,
    kind             TEXT    NOT NULL CHECK (kind IN ('person','pet','vehicle','place','object','org')),
    label            TEXT    NOT NULL,
    contact_id       TEXT,
    merged_from_json TEXT
);

CREATE INDEX idx_entity_kind ON entity (kind);

CREATE TABLE entity_appearance (
    entity_id  INTEGER NOT NULL REFERENCES entity (id) ON DELETE CASCADE,
    photo_id   INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    bbox       TEXT,
    confidence REAL    NOT NULL,
    PRIMARY KEY (entity_id, photo_id)
) WITHOUT ROWID;

CREATE INDEX idx_appearance_photo ON entity_appearance (photo_id);

CREATE TABLE relationship (
    entity_a   INTEGER NOT NULL REFERENCES entity (id) ON DELETE CASCADE,
    entity_b   INTEGER NOT NULL REFERENCES entity (id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL,
    weight     REAL    NOT NULL,
    first_seen INTEGER,
    last_seen  INTEGER,
    PRIMARY KEY (entity_a, entity_b, kind)
) WITHOUT ROWID;

CREATE TABLE event (
    id                   INTEGER PRIMARY KEY,
    kind                 TEXT    NOT NULL CHECK (kind IN ('trip','gathering','job','milestone')),
    title                TEXT    NOT NULL,
    time_start           INTEGER NOT NULL,
    time_end             INTEGER NOT NULL,
    place                TEXT,
    member_entities_json TEXT
);

CREATE INDEX idx_event_time ON event (time_start);

CREATE TABLE rollup (
    scope        TEXT    NOT NULL CHECK (scope IN ('person','place','month','year','event')),
    scope_id     TEXT    NOT NULL,
    summary_text TEXT    NOT NULL,
    stats_json   TEXT    NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (scope, scope_id)
) WITHOUT ROWID;

CREATE TABLE correction (
    id          INTEGER PRIMARY KEY,
    target      TEXT    NOT NULL,
    before_json TEXT,
    after_json  TEXT,
    user        TEXT,
    created_at  INTEGER NOT NULL
);
