-- Each agent's own sign-in for MCP over HTTP (spec §8, Design Law 7).
--
-- A token names its agent: an agent harness signed in with one is that
-- agent, whatever it calls itself, so the grants the owner gave one agent —
-- the face tools above all — cannot be borrowed by another. One token per
-- agent; issuing again replaces it. Only a BLAKE3 hash is kept, so a copy
-- of the database signs nobody in.

CREATE TABLE agent_token (
    agent      TEXT    PRIMARY KEY,
    token_hash TEXT    NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
);
