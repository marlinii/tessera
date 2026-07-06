-- Migration 0004 — embedding vectors (spec §6.1 VectorStore)
-- Stores per-photo embeddings, namespaced by model. `vec` is a little-endian f32
-- array (BLOB). Brute-force cosine search lives in the store for now; a sqlite-vec
-- index can slot in behind the same VectorStore trait later without touching callers.

CREATE TABLE embedding (
    photo_id INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    model    TEXT    NOT NULL,
    dim      INTEGER NOT NULL,
    vec      BLOB    NOT NULL,
    PRIMARY KEY (photo_id, model)
) WITHOUT ROWID;

CREATE INDEX idx_embedding_model ON embedding (model);
