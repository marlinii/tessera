-- A space of someone (spec §9.4, §10.5): its gallery is its album and every
-- photo the owner confirmed shows them — a childhood reel from everyone's
-- library, a parent's anniversary — less what was taken out of it.
--
-- `space.person_key`: whom it is of, by the sharing key a share would name
-- them by (migration 0029). Never leaves the hub.
--
-- `space_taken_out`: photos taken out of a space of someone. A photo there
-- because it shows them is not in the album, so taking it out of the album
-- would not take it out of the space. Putting it into the album again puts
-- it back.
ALTER TABLE space ADD COLUMN person_key TEXT;

CREATE TABLE space_taken_out (
    space_id INTEGER NOT NULL REFERENCES space (id) ON DELETE CASCADE,
    photo_id INTEGER NOT NULL REFERENCES photo (id) ON DELETE CASCADE,
    taken_at INTEGER NOT NULL,
    PRIMARY KEY (space_id, photo_id)
);
