-- v18 — vaults (spec §9.1, Design Law 6 as revised).
--
-- `photo.vaulted` was a boolean: one hidden area, hard-excluded from
-- everything. A vault is a container now — the owner makes them, names them,
-- locks them, and decides who else sees one. A photo is in at most one.
--
-- What a vault is for only makes sense with its lock: a locked vault's photos
-- are not in the timeline, the search index's answers, the counts, the brain,
-- or any agent's reach. Unlocked, they are ordinary photos again. The lock is
-- therefore the only thing that decides visibility, and it is per vault.

CREATE TABLE vault (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    -- Whether the vault re-seals itself when the daemon restarts. The owner's
    -- choice per vault, because "I left it open on purpose" and "I forgot to
    -- close it" are the same state to everyone but them.
    relock_on_restart INTEGER NOT NULL DEFAULT 1,
    -- The state to restore at startup; only consulted when the vault does not
    -- re-lock. A vault that re-locks always starts sealed.
    unlocked   INTEGER NOT NULL DEFAULT 0
);

-- Who a vault is shared with.
--
-- The transport is Phase 4 (`tessera-share`, spec §16); this is the record of
-- the owner's intent, so that when a peer layer exists it has something to
-- ask rather than a decision to invent. A peer not named here is told
-- nothing: not that the vault is empty, not that it is refused, not that it
-- exists (spec line 325).
CREATE TABLE vault_share (
    vault_id  INTEGER NOT NULL REFERENCES vault (id) ON DELETE CASCADE,
    peer      TEXT    NOT NULL,
    shared_at INTEGER NOT NULL,
    PRIMARY KEY (vault_id, peer)
);

ALTER TABLE photo ADD COLUMN vault_id INTEGER REFERENCES vault (id);
CREATE INDEX idx_photo_vault ON photo (vault_id);

-- Nothing that was hidden becomes visible by upgrading: whatever was vaulted
-- moves into one locked vault, which the owner can rename or break up.
INSERT INTO vault (id, name, created_at, relock_on_restart, unlocked)
SELECT 1, 'Vault', COALESCE((SELECT MAX(imported_at) FROM photo), 0), 1, 0
WHERE EXISTS (SELECT 1 FROM photo WHERE vaulted = 1);

UPDATE photo SET vault_id = 1 WHERE vaulted = 1;

-- One source of truth. Two would drift, which is how a vaulted frame came to
-- stand for a burst in the grid.
ALTER TABLE photo DROP COLUMN vaulted;
