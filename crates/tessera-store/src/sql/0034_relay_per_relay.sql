-- What was left on which relay (spec §9.3): a hub may leave its shares on
-- more than one relay, so each keeps its own record of the photos and
-- manifests it holds. Keys, epochs and who holds them are the collection's,
-- the same on every relay. Rows from before carry relay '' until the relay
-- they were made for adopts them.

CREATE TABLE relay_blob_new (
    relay      TEXT    NOT NULL DEFAULT '',
    collection TEXT    NOT NULL,
    name       TEXT    NOT NULL,
    epoch      INTEGER NOT NULL,
    digest     TEXT    NOT NULL,
    size       INTEGER NOT NULL,
    PRIMARY KEY (relay, collection, name)
) WITHOUT ROWID;
INSERT INTO relay_blob_new (relay, collection, name, epoch, digest, size)
    SELECT '', collection, name, epoch, digest, size FROM relay_blob;
DROP TABLE relay_blob;
ALTER TABLE relay_blob_new RENAME TO relay_blob;

CREATE TABLE relay_manifest_new (
    relay        TEXT    NOT NULL DEFAULT '',
    share_id     INTEGER NOT NULL,
    endpoint     TEXT    NOT NULL,
    digest       TEXT    NOT NULL,
    published_at INTEGER NOT NULL,
    PRIMARY KEY (relay, share_id)
) WITHOUT ROWID;
INSERT INTO relay_manifest_new (relay, share_id, endpoint, digest, published_at)
    SELECT '', share_id, endpoint, digest, published_at FROM relay_manifest;
DROP TABLE relay_manifest;
ALTER TABLE relay_manifest_new RENAME TO relay_manifest;
