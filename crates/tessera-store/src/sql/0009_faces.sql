-- FACTS layer: faces (spec §6 Pass 2, §7.1 face/person, Design Law 7).
--
-- OPT-IN, local-only: these tables are never synced, exported, or federated.
-- `face` holds detections + identity embeddings and an anonymous cluster
-- assignment; `person` is the user's one-tap label for a cluster; `face_scan`
-- is the per-photo completion marker that keeps the pass incremental and
-- re-runnable by pass_version.

CREATE TABLE face (
    id         INTEGER PRIMARY KEY,
    photo_id   INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    bbox       TEXT    NOT NULL,
    embedding  BLOB    NOT NULL,
    cluster_id INTEGER
);

CREATE INDEX idx_face_photo ON face (photo_id);
CREATE INDEX idx_face_cluster ON face (cluster_id);

CREATE TABLE face_scan (
    photo_id     INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    pass_version INTEGER NOT NULL,
    scanned_at   INTEGER NOT NULL
);

CREATE TABLE person (
    cluster_id   INTEGER PRIMARY KEY,
    display_name TEXT NOT NULL
);
