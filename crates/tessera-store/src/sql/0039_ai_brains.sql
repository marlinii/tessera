-- AI brains: what the owner adds to give the library a capability. Tessera
-- ships with none. A brain is a local model (family set) or a service (api,
-- endpoint and model set); a service's key is in the system keychain, and
-- only where to find it is kept here.
CREATE TABLE ai_brain (
    id          INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL,
    family      TEXT,
    api         TEXT,
    endpoint    TEXT,
    model       TEXT,
    key_id      TEXT,
    -- Where it really runs: 'this_computer', 'this_network', 'internet'.
    locality    TEXT    NOT NULL,
    destination TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    CHECK ((family IS NULL) <> (api IS NULL))
);

-- Which brain does each capability, which photos it may be given, and —
-- for a brain off this computer — when the owner accepted which warning.
CREATE TABLE ai_assignment (
    capability      TEXT    PRIMARY KEY,
    brain_id        INTEGER NOT NULL REFERENCES ai_brain (id) ON DELETE CASCADE,
    sensitive       INTEGER NOT NULL DEFAULT 0,
    vaulted         INTEGER NOT NULL DEFAULT 0,
    warned_at       INTEGER,
    warning_version TEXT,
    assigned_at     INTEGER NOT NULL
);

-- Every photo sent off this computer: where, for what, when. The brain's
-- name and destination are copied, so the record outlives the brain.
CREATE TABLE ai_send (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    brain_name  TEXT    NOT NULL,
    destination TEXT    NOT NULL,
    capability  TEXT    NOT NULL,
    photo_id    INTEGER REFERENCES photo (id) ON DELETE SET NULL
);
CREATE INDEX idx_ai_send_photo ON ai_send (photo_id);
