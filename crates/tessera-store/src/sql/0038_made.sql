-- What made a derived image (spec §11, Design Law 8): which model, whether a
-- trained model generated any of its pixels, and whether the file carries a
-- signed C2PA manifest saying so. A made image is never shown as a captured
-- one; these are what the badge and the manifest are written from.
ALTER TABLE derivation ADD COLUMN model TEXT;
ALTER TABLE derivation ADD COLUMN generated INTEGER NOT NULL DEFAULT 0;
ALTER TABLE derivation ADD COLUMN credentialed INTEGER NOT NULL DEFAULT 0;
