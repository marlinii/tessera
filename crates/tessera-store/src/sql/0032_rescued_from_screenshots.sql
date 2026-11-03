-- Rescued from screenshots (spec §10.4).
--
-- `appearance.photo_within`: where the photograph inside a screenshot is,
-- `[x, y, w, h]` as fractions of the frame, JSON. Written by the appearance
-- pass after the row, so analysing the screenshot again forgets it until
-- the pass finds it again.
--
-- `rescue`: what the owner made of a screenshot's photograph — rescued, as
-- `photo_id`, or turned down. One row per screenshot. A rescued photo that
-- is deleted leaves the row, with no photo: it was rescued, and the owner
-- deleted what they kept.
ALTER TABLE appearance ADD COLUMN photo_within TEXT;

CREATE TABLE rescue (
    screenshot_id INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    photo_id      INTEGER REFERENCES photo (id) ON DELETE SET NULL,
    dismissed     INTEGER NOT NULL DEFAULT 0,
    at            INTEGER NOT NULL
);
CREATE INDEX idx_rescue_photo ON rescue (photo_id) WHERE photo_id IS NOT NULL;
