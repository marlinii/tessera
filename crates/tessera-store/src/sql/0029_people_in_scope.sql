-- People in a share's scope (spec §9.2), Design Law 7.
--
-- `face.confirmed`: the owner has said this face is its cluster's person.
-- Only confirmed faces take a photo into a share by person (unless the owner
-- chose otherwise for that share); a detector's match does not widen what
-- leaves the hub.
--
-- `person_key`: what a share's scope names a person by. Random, because a
-- cluster number is reused once faces are re-detected or turned off, and a
-- share must never come to point at someone else. A cluster may hold several
-- keys after people are merged. Deleted with the faces, so a share naming a
-- key that is gone fails closed. Local-only, like the rest of the face layer.

ALTER TABLE face ADD COLUMN confirmed INTEGER NOT NULL DEFAULT 0;

CREATE TABLE person_key (
    key        TEXT    PRIMARY KEY,
    cluster_id INTEGER NOT NULL
);
CREATE INDEX idx_person_key_cluster ON person_key (cluster_id);

-- Everyone already named gets a key now.
INSERT INTO person_key (key, cluster_id)
    SELECT lower(hex(randomblob(16))), cluster_id FROM person;
