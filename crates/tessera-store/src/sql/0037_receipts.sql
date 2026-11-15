-- Content receipts (spec §14.1): the hub's signed word that a file with this
-- content was in this library at this time. One per photo; the first stands.
CREATE TABLE receipt (
    photo_id     INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    content_hash TEXT    NOT NULL,
    received_at  INTEGER NOT NULL,
    hub          TEXT    NOT NULL,
    signature    TEXT    NOT NULL
);
CREATE INDEX idx_receipt_order ON receipt (received_at, content_hash);
