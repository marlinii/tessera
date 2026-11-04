-- Which paired hub is whose (spec §9.3: "a pairing anchors naturally to a
-- contact"), Design Law 7.
--
-- Face-layer data, kept only on this hub and never sent, synced, or offered
-- to an agent. The person is named by their `person_key`, so an anchor
-- follows them through merges and fails closed once faces are turned off:
-- the key is gone, and every row here goes with it. `person_key` NULL is
-- the owner saying this hub is none of the people in their photos, so it is
-- not asked again.

CREATE TABLE peer_person (
    peer_id    INTEGER PRIMARY KEY REFERENCES peer(id) ON DELETE CASCADE,
    person_key TEXT,
    at         INTEGER NOT NULL
);
