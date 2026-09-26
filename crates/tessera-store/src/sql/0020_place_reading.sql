-- v20 — the address as it was read, kept apart from the name it is filed under.
--
-- The recogniser misreads the stamp about one time in five — `East St. Loiis`,
-- `Gatewa St. Clair` — and never the same way twice, so the photos taken
-- around one are what can correct it. That needs what was actually read, not
-- what an earlier correction made of it: correcting a correction compounds.
CREATE TABLE place_reading (
    photo_id INTEGER PRIMARY KEY REFERENCES photo (id) ON DELETE CASCADE,
    town     TEXT NOT NULL,
    county   TEXT,
    state    TEXT NOT NULL
);

-- Until now the reading and the name were the same thing, written once as
-- `{county} County, {state}` or `{state}`. Split it back.
INSERT INTO place_reading (photo_id, town, county, state)
SELECT photo_id,
       place_name,
       CASE WHEN instr(admin_area, ' County, ') > 0
            THEN substr(admin_area, 1, instr(admin_area, ' County, ') - 1) END,
       CASE WHEN instr(admin_area, ' County, ') > 0
            THEN substr(admin_area, instr(admin_area, ' County, ') + 9)
            ELSE admin_area END
FROM location
WHERE place_source = 'photo' AND place_name IS NOT NULL AND admin_area IS NOT NULL;
