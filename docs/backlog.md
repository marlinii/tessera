# Backlog — what real use has shown is missing

Everything here was found by running Tessera against a real library (831
utility-pole photos from a Samsung phone) and **looking at the interface** in a
browser. Nothing here is speculative; each item names what was observed.

Ordered by how much it costs the owner, not by how hard it is.

Items 1–8, 10 and 12–27 have been built. They are kept below, marked **done**,
with what the work turned up — several of them found a second bug on the way,
and those are worth remembering.

## Interface

### 1. The grid crops every portrait photo — done
`.tile { aspect-ratio: 1 }` with `object-fit: cover` put phone photos — which
are portrait — into square tiles, showing the middle third and hiding the rest.
On the field library that hid the burnt-in overlay carrying the index number
and the address, which is most of what makes those photos identifiable at a
glance.

Now rows of near-equal height, each tile the photo's own shape, nothing
cropped. A landscape frame sits beside a portrait one without either being cut.

### 2. Bursts are detected and never used — done
The library grouped bursts and picked the sharpest frame (`best_in_group`), and
the grid showed a "burst" badge — but every frame still took a tile.

The timeline now shows the keeper, badged `+4`, and clicking that badge opens
the rest in place. The count comes from the store, not from the page, because a
burst straddles a page boundary often enough that counting the frames in hand
under-reports it; `/api/groups/:id` serves the frames themselves.

**Found on the way:** `best_in_group` documented "ties go to the earlier frame"
and had no `ORDER BY`, so a burst of equally good frames got an arbitrary
keeper that could change between runs.

### 3. Identified assets are invisible — done
460 poles were entities in the brain, addressable by agents through
`find_entity` / `get_entity`. The GUI had no assets section, no asset view, and
no way to search them: the owner could not see the thing the library worked
hardest to learn.

`/api/entities` and `/api/entities/:id` now serve what only agents could reach,
most-photographed first and vault-invisible — an entity whose every photo is
vaulted is not listed, because listing it would be a promise the library cannot
keep. The sidebar has Places and Assets sections, `/assets` lists everything
with a filter, `/asset/:id` is one thing and its photos.

### 4. No routing — done
View state lived in React state only. A deep link always landed on the
timeline, the back button did nothing, no view could be shared, and no screen
but the first could be screenshot-tested.

Every view that can be named is now named in the URL — `/album/3`, `/event/12`,
`/asset/87`, `/search?q=…` — and the photo overlay is a query parameter
(`?photo=42`) because it opens over whatever is behind it, so closing it puts
that view back rather than the timeline. Sidebar entries are real links.

**Found on the way:** the built `index.html` referenced its bundle relatively
(`base: './'`), so *any* deep link asked for the bundle at `/album/static/…`
and got a blank page. The base is absolute now, and the build output moved to
`/static` so it can never shadow the app's own `/assets` route.

### 5. Nothing shows what could not be read — done
The header reported a count of unreadable files and there was no way to see
which files or why, though `DecodeStore::unreadable()` had returned exactly
that list, with a reason per file, all along.

`/api/unreadable` serves it; the header count is a link to a view that says
what each file is, why it could not be read, and that there is nothing to do —
the first build whose decoder understands them picks them all up.

### 6. Enrichment progress is a single number — done
"N to enrich" did not say what was happening or how fast.

The header stat now opens a panel with a row per pass, how far along it is, and
a live dot on whichever pass the scheduler last announced. The counts were
always in `/api/enrichment`; nothing in the interface had shown them. The notes
deliberately say what a pass costs in kind rather than in seconds — how long
one takes depends on which model is installed.

### 7. Smaller things — done
- Colour swatches are labelled and say that clicking searches.
- Watched folders show the whole path, ellipsised at the front, so two folders
  both called `photos` can be told apart. (The CSS trick that does it carried
  the leading slash to the end of the line — `tmp/ui/photos/x.heic/` — until
  the path was wrapped in `<bdi>`.)
- The photo detail modal was rendered and read for the first time, and was
  saying two things that were not true. It showed the stand-in captioner's
  output ("a solid gray image") as a description, and it listed all 29
  recognised lines of a field photo, 19 of which were misread foliage. Mock
  captions are not shown at all; the readable lines come first and the
  fragments collapse behind a click.

## Features

### 8. Corrections cannot reach assets — done
A misread index number (a 213 read as a 273) attached a photo to a pole that
does not exist, and the owner had no way to say so. Two sentences now, both
durable across every later rebuild:

- `asset-photo:{photo_id}` → `{"assets": ["index 213"]}` — what this photo is
  of, replacing what was read off it.
- `asset:{label}` → `{"label": "index 213"}` — what a thing is called, which
  merges it into that name when something already has it.

The photo modal shows what the library thinks a photo is of, with an × per
chip and a box to name the right thing; the asset view has a rename box that
follows the thing into whatever it becomes. Agents reach the same two targets
through `record_correction`, which now documents them.

### 9. OCR reads the overlay on about half the photos
Measured: an identifier was read on 462 of 831, correct 94% of the time where
read. Investigated and ruled out as a pipeline problem — the text region is
detected and mis-recognised, and downscaling, cropping to the overlay, and 2×
upscaling all made recognition worse rather than better.

**Also measured, later:** the recogniser returns a confidence of exactly 1.000
for every line, junk included, so confidence cannot rank or filter anything.
The interface works around this by showing lines that contain a lower-case
letter or a digit first — real overlay text does, misread foliage comes back as
runs of capitals — and collapsing the rest behind a click. That is a display
decision, not a fix. Improving this means a better recogniser.

### 10. The appearance pass decodes full-resolution frames — done
Embedding and tagging read the cached thumbnail; the appearance pass still
decoded the original for every photo, though it works at 128² and 512²
internally and Pass-1 quality had already measured sharpness and exposure from
the original at ingest. On 120 real photos that pass took 17.0 seconds; it now
takes 0.30.

The split is by where a fact can honestly be measured: a 384px thumbnail agrees
with the original on kind, colourfulness (within 0.015) and exposure (within
0.07), but reads sharpness 0.05–0.32 *higher*, so focus comes from Pass 1 and
the photo's true size comes from the record.

### 11. Known gaps carried forward
- **HEIC** — cannot be built or verified here (no libheif headers, no encoder
  for fixtures). A HEIC imports honestly today, is listed under "could not be
  read" with its reason, and will be picked up automatically when a decoder
  lands.
- **Faces** — the detector is still a mock. Needed before Phase 4 sharing, per
  the spec, and not before.
- **Live Photos** — pairing a still with its motion clip needs video ingest.

### 12. A pass run by a stand-in was indistinguishable from a finished one — done
Found while testing: a plain build has no OCR or CLIP model, so the stand-ins
read every photo, found nothing, and marked the work done — and because the
real ocrs reader shipped with the same pass version as the stand-in, installing
it later changed nothing. The library would have stayed silently textless
forever.

Each pass now records which provider produced its facts and redoes the work
when that changes, the same way the decode seam treats decoders. The daemon
names every provider at startup, `/api/enrichment` reports them, and the
header says "N passes without a model" — reachable even with nothing pending,
which is the state such a library ends in.

### 13. Nothing had been run past 831 photos — done
Phase 1's milestone is a 50,000-photo import. Run at last, from a library built
out of the real one: see `scale-50k.md`. Four things broke — the grid drew
every tile, a timeline page scanned the library twice per burst, listing
entities was a query per photo per entity, and importing used one core of
twelve — and all four are fixed and measured. The import went from 4h 01m to
49m; a timeline page from 509 ms to 3 ms.

### 14. The photo modal could not step through a burst — done
It knew it was looking at one and said so — "1 of 5 in this burst", whichever
of the five was open, because it had the size and not the position. The only
way to the other four was to close the photo, find the tile and expand it.

The frames are a strip under the picture now, in capture order, keeper
starred, open frame outlined and scrolled into view. Arrows step, the strip
clicks through, Escape closes — all ignored while the owner is in a text box,
where an arrow key means "move the cursor". Each step is a real navigation, so
Back walks the burst too.

**Found on the way:** the details of the frame just left stay on screen while
the next frame's load, and the correction controls were live over them.
Stepping fast could have written one frame's assets onto another. The panel
dims while it is stale and nothing can be written from it until it matches.

### 15. The assets list is flat — done
460 poles as "index 232 · 1 photo", four hundred times. Where a thing was last
photographed and when are both in the library already, so `/api/entities`
carries them — out of the same grouped query, no extra round trip — and the
view groups by place or by visit, with most-photographed as the third choice.
Grouping by something the library does not know for a set falls back to the
plain list rather than printing "Place unknown" over everything.

### 16. A correction could not be undone from the interface — done
Corrections outlive every rebuild, which is what makes them worth saying and
what made a wrong one permanent: the only answer was another correction on
top, with both on the record for good.

`DELETE /api/corrections/:id` withdraws one and rebuilds. It is an undo rather
than a rebuttal — the corrections that remain are folded from scratch, so what
comes back is the library's own reading. Verified end to end: a photo
corrected to "index 213", the thing renamed to "pole 4471", then both undone
in turn, back to the ticket the filename gave it. Owner-only; agents have no
tool to withdraw a correction, theirs or anyone else's.

### 17. The burst layer did not know about the vault — done
Found while building the strip in item 14, which needed `/api/groups/:id` to
be a list the owner can actually open. `photos_in_group` filtered on neither
status nor the vault, and `best_in_group` filtered on status only. So the
frames endpoint returned a photo whose pixels the same daemon answers with a
404; `group_size` counted it, badging a burst of three visible frames "+3";
and a vaulted sharpest frame became the keeper — the one photo the owner said
to hide, standing for the burst in the grid.

### 18. Bursts were grouped during the import and never after it — done
Grouping ran inside a cheap slice, guarded on the embed pass having just
claimed something, and that guard is only true while photos are still
arriving. Measured on a 33-photo import holding bursts of 3, 5 and 7: both
`bursts_grouped` events arrived before `scan_complete`, and a frame that
landed after the last walk was never put in its burst — four frames instead of
five, for good, until an unrelated later photo repaired it.

It is a whole-library walk like the brain rebuild, so it runs where that runs:
when the worker settles, and every `BRAIN_INTERVAL` during long runs. That
also answers the cost this file flagged last round — the walk no longer
repeats per embed batch, which at 50,000 photos was a full walk every 64
photos — and a daemon restart now regroups a library an older build left
half-grouped. The cost is promptness: during a long captioning run bursts
collapse within `BRAIN_INTERVAL` rather than within seconds.

### 19. A folder was announced as walked before the walk was recorded — done
`cargo test --workspace` failed one run in four on a loaded machine, on an
assertion that a watched folder remembers when it was walked. Not the test's
fault: `scan_folder` sent `ScanComplete` and only then spawned the write that
records `last_scanned_at`, leaving a window the width of a blocking-pool
queue. `ScanComplete` is what everything else waits on before asking what the
walk did, and in that window the library answers "never walked" about a folder
it has just finished walking. The write goes first now.

### 20. The vault hid a photo's pixels and not its facts — done
Measured on a running daemon: `/api/timeline` and `/api/search` both listed a
vaulted photo by path, `/api/photos/:id` served its whole record — location,
EXIF, recognised text, captions — and only the thumbnail and the file answered
404. The grid drew a tile with a hole in it, and anything that could reach the
daemon could read what the library had learned about a photo the owner had put
away. MCP, the brain and the rollups were scrupulous; the owner's own HTTP API
was the hole.

`photo.vaulted` is gone. A vault is a container the owner makes, names, locks
and shares, and the lock is the only thing that decides visibility — the same
absence everywhere when sealed, ordinary photos when open. Enforcement is one
predicate carried by every query that answers what is in the library, because
the old rule was written by hand in nine queries and absent from thirty, which
is exactly how it drifted. Deleting a vault asks what becomes of its photos and
has no default. See [`vaults.md`](vaults.md) — including the two places this
knowingly departs from the master spec.

### 21. The place was in the photo and nothing read it — done
The complaint was that the library said "Cape Girardeau" where the burnt-in
text said "Marble Hill, Bollinger County". Measured before changing anything,
on twenty real field photos, it turned out to be worse and better than that:
for the eight rural ones the geocoder named **nothing at all**. It knows
cities of 15,000 and up and refuses to name a place more than 50 km away —
which is right, and which means that out in Gallatin County it has no answer,
while the photo has been carrying `Shawneetown · Gallatin County · Illinois`
in the corner the whole time.

The address is read as a *column*, not by reading order. Reading order does
not work: on a real frame the line directly above "Gallatin County" was "M",
and the one above that was a bar on the map inset. The stamp is a panel whose
lines share an edge — every one ends within 1% of the frame's width of the
others, while the map labels sit hundreds of pixels away — so the parser
anchors on the one line whose shape is unmistakable (the coordinate pair) and
takes the lines below that line up with it.

After: **11 of 20 photos are named from their own face**, 7 from the geocoder,
2 not at all. The six rural ones the geocoder could not name now have their
villages — Shawneetown, Equality, Junction, Ridgway — and four in the St.
Louis area are corrected from "East Saint Louis" to **Sauget**, the village
they were actually in, which is the original complaint exactly.

Coordinates are never taken from the stamp. The recogniser drops decimal
points and turns 3 into 8 (`37.73` came back as `87.73`); the shape of that
line says "the stamp starts here" and nothing more. The EXIF stays the source
of where a photo was taken. `location.place_source` records which of the two
named the place, and the photo view says "read off the photo" when it was.

**Found on the way:** `ocr_demo` loaded images with `image::open`, which does
not apply EXIF orientation — so the demo read every upright phone photo
sideways and made the recogniser look useless. The pass itself was always
correct.

### 22. A misread town was stored as the place — done
The last round measured it as 1 of 11 addresses. Measured properly, on every
third photo of the field library (983 frames, 188 addresses read), it is
about **one in five** — and the county is worse than the town. Counties pick
up map labels on the same line (`Gatewa St. Clair`, `1 Fementar School St.
Clair`) and lose their capitals (`Tayette`, `Payette`, `Hayette` for
Fayette); towns come back as `JDayton`, `ARA  Sauget`, `East St. Loiis`,
`Nashington Court House`. So grouping readings by county, which the last
round suggested, would have grouped them by the thing most often wrong.

What the survey also showed is what makes it fixable: **no misreading ever
repeated.** Every wrong spelling appeared once, next to several photos of
the same job that agreed with each other. So a reading is weighed against
the others taken nearby — its own ~17 km grid cell and the eight around
it, in the same state — and replaced only by
a spelling that is clearly the same name misread — a letter or two off, or
with junk glued to the front — that at least two nearby photos agree on,
and more of them than agree on the original. A lone reading is kept: one
photo in a village is still that village's only witness. On the survey, 37
readings were corrected and none were made wrong.

The raw reading is now kept in its own table (`place_reading`, migration
0020, backfilled from what was filed), apart from the name the photo is
filed under. Corroboration always starts from what was read, never from an
earlier correction, so it can be re-run freely and a photo whose neighbours
go away returns to its own reading. It runs with the other whole-library
walks, before the brain is rebuilt. Vaulted photos neither vote nor are
re-filed.

**Found on the way — the parser was making some of the mistakes itself.**
`St. Clair-County`, `St. ClairCounty` and `Madison Count` were not
recognised as counties, so the line was taken as the *town* ("St.
Clair-County, Illinois"); re-read, those frames now give O'Fallon,
Bethalto and Sauget. And `fold()` turns `v` into `y`, but street words were
compared unfolded — so `avenue`, `drive`, `lane` and `place` could never
match, and the tail of an address (`AvenLe`) was filed as a town. That frame
now names nothing, which is the right answer for it.

**Still wrong, and not answerable this way:** a reading with no
neighbours to outvote it (`Kirkwooc`, one photo), one too mangled to be
recognisably the same name (`DaVior` for Dayton), and a town split across
two lines (`Washington Court` / `House`, filed as `House`).

### 23. Undoing a face's name put back the wrong one — done
Filed as "undoing a first name leaves the label", which it did: the store had
no way to make a cluster anonymous again. Looking at it found the worse half.
Undo restored the undone correction's `before`, which is only right when the
undone one was the latest. Named Al, then Bo, then Cy — taking back the Bo
put **Al** over Cy, who was still on record. Undo now sets the label to the
last name still on record for that cluster (the same fold every other
correction gets), and `FaceStore::unname_person` makes it anonymous when
none is left. The target is matched exactly, since `person:1` is a prefix of
`person:12`.

### 24. No agent could be let into a vault — done
Spec §9.1 says vaulted photos are hidden from local agents by default *with a
per-agent override*; only the first half was built. The owner can now let
one named agent into one vault, from that agent's page. It is a grant like
any tool's — `vault:{id}` in the same table, audited the same way, cleared by
"Reset to defaults" — and it reaches photos only while their vault is
unlocked: the grant says who may look, the lock says whether anyone can.

The ten places the MCP tools each filtered out vaulted photos on their own
became one `Sight`, worked out once per call from the agent's grants and the
vaults open right now. Only the read tools take it. Tagging, re-tiering,
editing and presenting a vaulted photo stay out of every agent's reach —
a grant to look is not a grant to act — and the graph and the context
resources never held a vaulted photo to begin with.

**Found on the way:** a vault's id can be handed out again once the vault is
deleted. A grant left behind would have been waiting for whatever vault came
next with that number, so deleting a vault now deletes every grant into it,
in the same transaction. It does not follow the photos into a vault they are
moved to: the owner granted a vault, not its contents.

### 25. A share was only there while the owner's computer was on — done
Two hubs could share an album, but only while both were running: close the
owner's laptop and the crew saw nothing, and could add nothing. Spec §9.3
calls for encrypted collections synced through a relay queue.

Now a relay (`tessera-relay`, `tessera relay` in the bundle) keeps each
share sealed to its peer, each photo once under the album's collection key,
and an inbox for contributions; peers collect into a local mirror, and the
Sharing screen says when an answer came from there. Measured on loopback
with real 12 MP field photos: an album of three published in 1.8 s (six
sealed renditions, 6.4 MB); with the owner stopped, the crew listed it with
places, opened previews instantly and originals in under a second — each
byte-identical to the owner's file — and left two photos that the owner
imported when it came back. A revocation reached the relay within seconds,
and the relay held nothing at all afterwards. See `docs/sharing.md`.

**Found on the way:** the inbox was drained after the album's photos were
sent, so a contribution only reached the other peers one publish later — it
is drained first now. And dialling an offline hub waited for QUIC's own
timeout, half a minute, per request: a grid of previews would have taken
minutes before falling back. A six-second dial timeout, and thirty seconds
of remembering a hub did not answer, made the first request six seconds and
the rest instant.

### 26. A share could only be one whole album — done
Spec §9.2 grants a *scope*: albums, places, date ranges, tags, folders, less
exclusions. A share was one album, so "Missouri, but not what I tagged
private" meant building and maintaining an album by hand, and a narrower
share of an album was impossible.

Now a share holds a scope: selections taken in (every condition in one must
hold) less selections left out, decided on the owner's hub each time the
peer asks, so photos that come to match join the share and photos that stop
matching leave it. The peer sees only the share's name, never the scope,
since its exclusions would say what is being kept back. To take a photo in,
only the owner's own tags count; a detector's guess does not widen a share.
The Sharing screen builds a scope row by row and says how many photos it
would share before anything is granted. Checked against two real daemons on
twelve of the pole photos: "Missouri, except #private" previewed 7 of the 8
Missouri photos, the crew saw a share called "Missouri" holding those 7 with
their places, and a contributing share with no album was refused in words.
See `docs/sharing.md`, "Scope".

**Found on the way:** relay collections were keyed by album. With scopes,
two shares of one album can hold different photos, and keys handed to the
narrower one would have opened the wider one's photos on the relay. A
collection is now one scope. Migration 0023 re-files what is already there
under the album's scope key, so nothing is sent again. The share table had
to be rebuilt to drop its required album, and SQLite's deferred foreign keys
do not survive renaming a table into place: the violations counted when the
old table is dropped are never uncounted. The migration renames the old
table aside first and rebuilds `contribution` to point at the new one.
Finally, asking whether one photo was in a scope took 10 ms at 50,000
photos, because `IN (subquery)` built the whole album or tag set per
question, and every fetch of a photo asks. Correlated `EXISTS` lookups, with
the photo pushed into each selection, made it 30 µs.

### 27. A vault could be "shared" and nothing carried it — done
The Vaults screen took a peer's name in a text box and recorded it; nothing
ever left the machine. Now a vault is shared like anything else: a share
whose scope names it. Only that share reaches in, only while the vault is
unlocked (the same lock the owner and agents answer to), and only live —
never onto a relay, which is read while the owner is away and the vault is
sealed again. Checked against two real daemons: a place share that took in a
St. Louis photo stopped holding it the moment it went into a vault (7 → 6),
open or not; the crew saw "Paperwork" holding 0 photos while it was locked,
2 when it was unlocked, and got "no such photo" for one of them as soon as it
was locked again. The owner's own count says "0 photos · 🔒 2 more while
unlocked", so a sealed vault does not read as empty.

**Found on the way:** SQLite gives a deleted vault's id to the next vault
made — so a share naming vault 3 would have reached into whatever vault
became 3 next. Deleting a vault now revokes every share into it. And the old
free-text records were dropped, not converted: a name typed in a box is not
a grant. One detour on the way was a loopback-only quirk — a restarted hub
has a new port and loopback has no discovery — noted in `docs/sharing.md`.

### 28. A peer's agent could not ask anything — done
Spec §9.3 promises agent passthrough — your agent → your hub → her hub →
her policy → a filtered answer — and §8.7 an owner's switch over it. Peers'
people could look through a share; their agents had no way in, and the
owner no way to say yes or no.

Now each share has an **agents** switch, off unless the owner turns it on,
changeable in place. A peer's agent calls `list_peer_shares` and
`search_peer_share` on its own hub, which asks the owner's hub live; the
owner's policy answers from exactly what the share's memory dial already
carries, refuses in words when a question needs more, and records each
question with its answer under the peer. The peer tools are off by default
on the asking side too, in their own group on the Agents screen. Checked
against two real daemons on the pole photos: with the Missouri share shut,
the crew's agent saw it counted under `closed_to_agents` and was refused in
the owner's words; opened, it found the six photos, one in Ferguson and two
on 26 June; shut again, refused again — and the owner's audit read
`in Ferguson: 1 of 1 photos`.

**Found on the way:** the audit first wrote a one-day question as
"2026-06-26–2026-06-27", because the span the hubs exchange ends at the
next midnight. It now names the last day asked about, and "on 2026-06-26"
when there is one.

### 29. Counting a large share took most of a second — done
The Sharing screen counts every live share, and the owner's count of a
share naming a vault runs the scope twice: once as it stands, once as if the
vault were open. Measured at 50,000 photos (`tessera-share/tests/perf.rs`,
release): 0.46 s for what a peer sees, 0.85 s for the owner's view — per
share. The scope query selected ids and then loaded each photo on its own.
It now returns whole rows in the one query, and the sealed count is taken
in the same pass: 0.10 s and 0.11 s.

Also measured, and kept: a live contribution answers only once it is
imported, 0.38–0.44 s for a 2.5 MB field photo between two release daemons,
sending included. Answering before the import would save a fraction of that
and leave the sender not knowing whether it landed.

### 30. The peer audit was a wall of lines — done
Opening a shared album fetches every preview, and each is its own entry, as
it should be in the log. On the screen, a run of fetches through one share
is now one line saying what went — checked against two real daemons:
`fetch ×7 · 6 previews, 1 original · 2.2 MB` — and opens to the requests
themselves. Any other request repeated with the same answer is one line with
a count. On the e2e library that took the owner's view from 44 lines to 26.

**Found on the way:** most of what was left was twenty "pair — already
paired" lines, each a failed attempt to reach a hub restarted on loopback.
A fresh invite from a hub already paired was refused before its address was
learned, so it could not repair anything, and the dial was not even tried
for thirty seconds after a failure. Now redeeming it refreshes the address
on both sides — the transport has just proved where that key is — and skips
the memory of the failed dial: 502 to answered in 0.04 s.

### 31. Nothing brought back a day — done
Spec §10.4 promises rediscovery; the first piece is **On this day**: what
was photographed on today's date in earlier years, a row a year, the best-
looking first, one frame per burst. It leaves out what highlights leave out
— screenshots, documents, vaulted — and anything tiered sensitive, since a
memory surfaced unasked should not be a scan of a passport; a photo the
appearance pass has not reached yet is let in, so it works from the first
scan. "Today" is the viewer's, sent by the screen; the day matched is the
camera's own date, since capture times are its wall clock. It sits at the
top of Highlights and says nothing when there is nothing, and agents get it
as `get_on_this_day` (granted by default, like the other reads). Checked on
the pole photos with the browser's clock set to 1 July 2027: "A year ago —
2026", all ten from that morning. 14 ms at 50,000 photos; 59 ms if every
one of them was taken on the day asked.

**Found on the way:** the 50k smoke test had been failing — page 51 of the
timeline took 49 ms, longer than reading the whole library. Since vaults
(migration 0018), every view carries `vault_id IS NULL`, and SQLite answered
it with the vault index — which narrows nothing, since nearly every photo is
in no vault — and then sorted all 50,000 rows to find one page, instead of
walking the timeline's own index. The condition now tells the planner not
to use that index: page 51 takes 0.23 ms. Under the old plan it got worse
with every photo added. And Highlights said "No photos here yet — watch a
folder to begin" under a row of photos while the appearance pass had not
run; it now says the best photographs show once the library has looked at
each one.

### 32. Nothing let several people share one gallery — done
Spec §9.4's spaces, shaped by the owner's call: whoever makes a space owns
it, and shares it member by member with one of three permissions — view (a
*share*), add, or add and remove (both *collaborations*). A space is one of
the owner's albums plus a share of it per member, so everything a share
already did — scope, vaults, dials, relay, audit, revocation — carries over;
new are the `curate` role, the `Remove` request, membership (migration
0026), and taking a photo out of an album at all, which nothing could do
before. Removing takes a photo out of the space, never out of anyone's
library. A member is shown which photos they added, never who added the
rest. Checked with two daemons in the browser: the owner made "Reunion
2026" and added the crew as an add-only collaborator; the crew sent two
photos ("added by you"), had no Remove; promoted to add-and-remove, took
one of the owner's photos out (`took f1c03512c6f7 out` in the owner's
audit, 6 → 5 for everyone); closing it left the crew with nothing and the
owner's album with all five.

### 33. Spaces: your own photos, each other's names, removal while away — done
The owner's calls after #32: an add-only collaborator may take out what they
added (`you can only take out photos you added` for anything else); members
see each other by their hubs' names and roles, and who added each photo;
and a removal asked for while the owner is offline is left in the owner's
relay inbox and decided — by the rules then — when the owner is back.
Checked with two daemons and a loopback relay: the crew saw "added by
Office" under the owner's photos and Remove only under its own two; took
one out live; with the owner stopped, took the other out from the relay
copy ("comes out when Office is back"); the owner, restarted, audited
`via the relay: took c0168170643e out` and the space went 4 → 3.

Follow-up, the owner's catch: the "coming out" label lived only in the open
page, so a reload lost it. The member's hub now keeps its own note of each
removal it asked for (migration 0027, `Hub::settle_removals`), settled when
it next looks — gone is done, still there is asked again live — and a
refusal is said until read. Checked in the browser: removal with the owner
stopped, page reloaded, label still there; owner restarted, label and photo
gone.

### 34. A space could not be told as a story — done
Spec §10.5's artifacts, the part that needs nothing new from the library:
a space's photos from everyone in it, told as an event (chapters by its
pauses, moments several people caught marked as angles), as progress (Day
1, Day 8…, with where was new), or as a year (a dozen a month). One
generator for owner and member, so a member's story holds only what their
share shows; saved as one self-contained web page. Checked in the browser:
the owner's "Picnic" told as an event ("4 photos from 2 people, 9:19 – 10:13
AM"), the crew's as progress, the crew's page saved (184 KB, four pictures
inside, opens from disk).

### 35. Nothing knew which photos had been forgotten — done
§10.4's second rediscovery piece. **Forgotten gems** are good photographs —
the library's own best quarter by the appearance score — taken more than a
year before the viewer's today, and never opened in Tessera; those taken at
a trip or gathering (+0.15) or whose real caption mentions people (+0.10)
come first. Never work (a photo inside a job event), never sensitive, one
frame a burst, at most two a day. "Opened" is new: migration 0028 keeps a
row per photo the owner opened (`POST /api/photos/:id/viewed`, sent by the
photo viewer); an agent reading a photo does not count. `GET
/api/forgotten-gems?date=` for the Highlights screen, under On this day;
`get_forgotten_gems` for agents, granted by default like the other reads.
Library history begins when tracking does, so at first every old photo is
unopened — the bar and the per-day cap keep that from flooding the row.
Checked in the browser against a backdated copy of a real 14-photo
library: one gem (2024), opened, gone on reload. "Emotionally rich" is read
from occasions and caption words, not faces: the face detector is a
stand-in.

### 36. A story spread its photos instead of choosing them — done
A year showed a dozen photos a month, spread evenly over it, because a
member's hub had no quality scores for the owner's photos. Now a share
carries each photo's aesthetic score (`RemotePhoto.score`, two places)
whenever its memory is facts or more — a fact about the photo, like its
place — and a year's month shows its best dozen: the best first, one a
moment and two a day while others are left, each limit giving way only
when nothing left meets it, so one great afternoon gives its best frame
and the ordinary days still appear. A chapter of more than one photo
names its best as its cover (`Chapter.cover`), larger on the screen and
in the saved page. Unscored stories behave as before. Checked against two
hubs: owner and member chose the same cover from the library's scores
and the share's.

### 37. Nothing showed who is in the owner's life, and with whom — done
Spec §10.3, "the circles". The face layer knew each person's photos and
nothing put them side by side. `FaceStore::circles(limit, min_photos)`
counts each person's photos and each pair's shared photos per capture
year (two grouped queries; active photos outside a locked vault; undated
photos count toward totals and no year), and `photos_together(a, b)` is
the gallery behind a tie. Routes `GET /api/circles` (default 40 people
with ≥ 2 photos) and `GET /api/people/:a/with/:b`. The Circles view
(`/circles`, linked under People) lays people out once from all years —
a small deterministic force layout in which ties of under 8 % of the
strongest are drawn but do not pull, so groups separate instead of
collapsing into one ball — and the scrubber changes sizes and lines,
never positions: each year drawn on one scale, people absent that year
left as faint dots, a play button to walk through. A circle opens the
person; a line, or a row of "most often together", opens `/together/a/b`.
Owner-only: the face layer is never shared or offered to an agent, and
there is no MCP tool for it. Checked on a seeded library of 474 photos
across 2016–2025: the family, the crew (from 2019) and old friends
settled into their own corners, and the scrubber showed the crew arrive
and a grandparent fade. Not built: federated circles across hubs
(Phase 5). The detector behind it became real in #39.

### 38. The library could not say what it adds up to — done
Spec §10.6, the "you" dashboard. `InsightStore::you_stats(top)` (new
`tessera-core::insight`) reads, in one call over active photos outside a
locked vault: totals and the span of years; photos a month; the places
returned to most — ranked by distinct days, not photos, so three visits
beat one busy afternoon — with each place's years and mean position;
countries; cameras and phones from EXIF `Make`/`Model`, cleaned of the
reader's quotes and merged ("Apple iPhone 13", not `"Apple" "iPhone 13"`;
"NIKON D750", not "NIKON CORPORATION NIKON D750") with first and last
use; and a quarter-degree travel grid. `GET /api/you` adds the eight
most-photographed people from the opt-in face layer. The screen (`/you`,
in the sidebar under Highlights): four stat tiles, a bar a month with a
hover readout, places and people as aligned bar rows linking to a search
and to the person, a device history drawn as spans across the years,
and the travel grid on plain latitude/longitude fitted to the data —
no basemap, because tiles would have to come from a server that would
then know where the owner has been. Place names on the grid are placed
greedily and skipped where they would collide. 232 ms at 50,000 photos
with places and EXIF (release, `perf_tests::you_dashboard_at_50k`).
Checked on a seeded library of 2,005 photos over ten years.

### 39. Faces were a stand-in, and nothing asked before turning them on — done
The face pass had only `MockFaceDetector`, and the daemon never attached
one, so People, the circles and the dashboard's people were empty on a real
library. Now `tessera-ai::YunetSfaceDetector` (feature `faces`): YuNet
2023mar finds faces (MIT), SFace 2021dec embeds them (Apache-2.0) — chosen
over InsightFace, whose weights are non-commercial — as ONNX on rten,
CPU-only. The files (39 MB) download from the OpenCV zoo on first use and
are refused unless they match pinned SHA-256s; `TESSERA_MODEL_DIR` points
at a folder that already holds them. SFace is an old export, and
`onnx_patch::modernize` fixes three things rten will not run, without a
protobuf dependency: `Dropout`'s `ratio` attribute, 174 weights listed as
graph inputs, and node names equal to the values they make. Photos are
letterboxed into YuNet's 640² frame; faces under 36 px are skipped; each
is aligned to the ArcFace five-point template by a least-squares
similarity transform and embedded. On public-domain White House photos:
60 ms a photo plus ~20 ms a face (release), one man 0.69–0.83 to himself
across six photos, relatives at most 0.43 to each other — so "same
person" (`FaceDetector::same_person`, new) is 0.45: an angled shot may
start a second cluster, a daughter is never filed as her mother. On
those ten photos: 19 faces, 14 clusters, no false merge.

**Consent.** Faces run only after the owner agrees to
`docs/faces-consent.md` in the app (`/faces`); the version recorded is a
hash of the text, so changing a word turns faces off until it is read
again. `GET /api/faces`, `POST /api/faces/consent {version}` (a stale
version is refused; the models load before consent is recorded, so a
failed download records nothing), `DELETE /api/faces` — which clears the
detector, waits out any batch in flight (`AppState::face_pass`), then
deletes in one transaction every face, scan, name, name correction, the
consent and the provider record (`FaceStore::forget_faces`). The daemon
holds a `FaceLoader` and resumes faces at start when consent is current.
**The wording is a draft awaiting the owner**, marked so on screen.
*(Superseded by #61: faces are on by default, and only sharing people asks.)*

Found on the way: a re-detection — a new face provider, or a decoder
change — renumbers clusters, and names were kept by cluster number, so
they would have landed on strangers. Both now clear names with the faces.
Carrying names across a re-detection by photo overlap is not built.

### 40. A peer's agent could find a photo and never see it — done
The owner's call: an agent may see a peer's photo **when the share lets
agents in and carries pictures** — the two switches the owner already
turns, agreeing, and nothing new to ask. Wire `Request::Look {share,
photo}` ("look" in the audit); policy `look` refuses with
`AGENTS_NOT_ALLOWED` or `NO_PICTURES_FOR_AGENTS`, then is a person's
fetch at preview size — scope, vaults and sensitivity as ever — and
records `an agent looked at <hash>`. Previews only, even on a share that
carries originals; live only, never from the relay. `Hub::remote_look`
on the asking side; MCP `view_peer_photo {peer, share, photo}` (peers
group, off until granted) returns the preview as MCP **image** content —
the first tool to: a result may carry `$image {mimeType, data}`, which
`protocol` sends as an image item beside the text. SKILL.md now covers
the peer tools. The Sharing screen's switch reads "their agents may
search and look". Checked hub to hub (`tests/agents.rs`) and daemon to
daemon over MCP (`share_api_tests`).

### 41. Nothing could share "every photo of Mom" — done
Spec §9.2's people in a scope, the owner's call after #39. `Selection`
gains `person` (a key) and `unconfirmed`; the store evaluates it, and it is
the one condition read from the face layer. **Taking in** takes photos
with a *confirmed* face of the person (`face.confirmed`, migration 0029),
or any match when the owner chose `unconfirmed`. **Leaving out** takes out
any match, every photo with no `face_scan`, and — when the key is gone —
everything. People are named by `person_key` (random, per cluster, kept
through renames; moved on merge; deleted with the faces), so a share can
never come to name someone else after re-detection reuses cluster numbers.
`ShareStore::scope_person` is the sharing path's only other read: a name
for the owner's screen and the default share name. Grants refuse a person
who is unknown or unnamed.

Owner's side: `FaceStore::{person_named, merge_people, unmerge_people,
person_faces, get_face, confirm_faces, unconfirm_faces, move_face,
named_people}`; routes `GET /api/people/:id/faces`, `POST
/api/people/:id/confirm`, `POST /api/faces/:face/not-them`, `GET
/api/faces/:face/crop` (the face cut from the original, through the
decoder the pass used), `GET /api/share/people`; naming answers
`same_name` and waits for `merge: true|false`. Corrections `faces:`,
`face:` and merging `person:` are undone by putting faces and keys back.
Share preview and overview carry `people {people, waiting, held_back}`;
`GET /api/faces` counts person shares, and the Faces screen warns. UI:
"a person" condition in the share form (named people, "n of m
confirmed", "also send photos I haven't confirmed"), face review on the
person page (crops also before naming, so a crowd says who is meant),
merge question, warnings on shares naming someone gone. Consent text now
names sharing as a purpose — which, being a new version, asks again.

Checked: store (`share_scope_tests`, 5 new), hub to hub with the wire
inspected for keys, boxes, clusters and faces at full content and rich
memory (`tessera-share/tests/people.rs`), daemon (`api_tests`), and two
release daemons with real faces on the White House photos — names,
UI confirms, a UI merge of two Biden clusters, a share of Barack Obama
built in the form (4 confirmed sent, the fifth held), "the library except
Michelle" (8 of 10, her unconfirmed matches held back), faces off (both
shares to 0; owner warned on the Sharing screen), faces on again and
Obama renamed and confirmed (both stay at 0).

Found on the way: the person-scope SQL as a correlated `EXISTS` took 23 s
at 50,000 photos — now set membership, 6 ms / 85 ms. And the photo grid
called every photo of a person, event, album, "together" or agent
result "could not be read": those lists arrive as bare ids, and the grid
took a missing size for an unreadable file. It now waits for a size the
library *recorded* as missing.

### 42. A new detector forgot everyone — done
The owner's call after #41. A new face detector, or a new decoder, found
every face again, and cleared names, confirmations and keys with them, so
every share by person stopped. Now what the owner made of the faces is
carried onto the faces found in the same places (`tessera-store/src/
carry.rs`). A face the owner *shaped* — in a cluster with a name or a key,
confirmed, or taken out of someone with "not them" — keeps its row (so
its corrections still undo), its cluster and its confirmation; the others
were the detector's guesses, and go. On a re-detection every template is
emptied at once (`face.embedding` zero-length: an *earlier* face) and every
scan made stale rather than deleted (`pass_version = 0`), so shares hold
exactly what they held while it runs: a waiting face still counts as what
it was, and a photo's earlier scan stands for "leaving someone out" until
the new detector has looked. Re-scanning a photo (`put_faces_in`, now told
the frame it looked at — migration 0030 records it on `face_scan`) pairs
each earlier face with the new face that overlaps it most — boxes as
fractions of each scan's frame, IoU ≥ 0.3 with one centred in the other,
one to one — and the pair takes the new box and template. One not found
again stays earlier, its box moved into the new frame when the frame is
the same picture at another size, and is shown on its person's page as
*earlier detector* for the owner to keep or take out; the Faces screen
counts those waiting and those not found (`FaceStore::earlier_faces`).
Photos holding earlier faces are scanned first, so the people named in
them have their new templates before what only the new detector sees is
grouped. A new cluster is numbered above every number a face, a name or a
key holds (`FaceStore::max_cluster_id`), in the pass and in "not them", so
no stranger takes the number of someone whose faces are not back yet.
(That was already wrong before: a named person whose photos had all gone
lost their number, and their name, to the next stranger.) The one
exception: replacing a stand-in detector with a real one starts clean,
since a stand-in's boxes are no one's face. The same rule applies to a new
pass version of the same detector, photo by photo.

Checked: `carry` unit tests (pairing across box conventions, neighbours,
frames of another size and shape), store (`carry_tests.rs`, 7: new
detector, new decoder, a face found where someone else was, undo after,
stand-in, same detector, held numbers), the pass end to end with the mock
(`face_pass_tests`), 50,000 photos (`perf_tests::redetection_at_50k`: the
reset 84 ms, the next batch 35 ms, 0.07 ms a photo), and two release
daemons with real faces on the White House photos: Obama (4 confirmed, a
"not him"), Michelle (1 of 2 confirmed), Biden named, three shares to
Grandma — then the Office's decoder record set back a version and the
daemon restarted. Every face was found again by YuNet/SFace; names, keys,
the four confirmations and "not him" carried by row; the eleven unnamed
faces regrouped under numbers above 15; Grandma's three shares held the
same photos to the hash; undoing the "not him" and the confirmation made
before the re-detection worked after it.

### 43. A space could not be of someone — done
Spec §9.4 and §10.5's childhood reels and anniversary retrospectives,
after #41. A space may now be made *of* a person the owner named
(`POST /api/share/spaces {…, person: key}`; `policy::open_space` takes
the key and refuses one unknown or unnamed, as a grant does). Its gallery
is `Space::scope()`: the album, and every photo the owner confirmed shows
them — the rules of a share by person, so a photo confirmed later joins
for every member at once, nothing of the face layer travels, the key
survives renames and re-detection (#42) and is lost with faces turned off,
when the space holds its album. A photo there because it shows them is in
no album, so taking it out — a curator's `Remove`, or the owner's new
`DELETE /api/share/spaces/:id/photos/:photo` — goes through
`policy::take_out_of_space`, which also notes it in `space_taken_out`
(migration 0031) and so leaves it for every member; the member's scope
leaves out `Selection::taken_out_of`, a condition only a space's own
shares may carry (a grant refuses it, a scope refuses it taken in). Putting
the photo into the space's album again — the owner, or a member's
contribution — brings it back. A contributor still takes out only what
they added. Album-only spaces' scopes, and so their relay collections, are
unchanged. The owner's card lists what members see
(`GET /api/share/spaces/:id/photos`, not the album), says whom it is of,
and how many photos of them wait for confirmation; the owner's space story
is told from the same scope. The new-space form offers "of <person> (n of
m photos confirmed)" and names a new space for them.

Checked: hub to hub (`tests/spaces.rs`: confirmed photos only, a
member's addition beside them, confirming later, a contributor refused and
a curator allowed to take one out that is in no album, back again by the
album, nothing of the key on the wire, faces off), the API
(`share_api_tests`: card, photos, the owner taking out, a grant refused
`taken_out_of`), and two release daemons with real faces: a space "of
Barack Obama" made in the UI, Grandma added as a collaborator, her hub
listing the same four photos as his share, one taken out on the owner's
card and gone from hers.

### 44. Photographs lived and died inside screenshots — done
Spec §10.4, "rescued from screenshots". A picture someone sent in a chat,
a frame of a call, a post in a feed: the only copy is often a screenshot,
filed among receipts and conversations and never seen as a photo. Now the
appearance pass (version 3) looks inside every screenshot for one
(`tessera-ai::rescue`, no model): a pixel is *busy* when it differs from
its right or lower neighbour at all — an interface's fills are exact, in a
lossless screenshot and in a lossy one's flat blocks, while even a studio
portrait's backdrop steps a level here and there — and the photograph is
the largest rectangle busy nearly throughout (≥ 72 %), found from rows
busy across the screen, tightened by columns and rows, its edge lines
peeled while less busy than a photograph (a lossy screenshot's ringing, a
line of text run up to it), and widened across lines only partly flat (a
window burnt to white is as flat as chrome, but the curtain is beyond it)
to a line flat all the way across or the frame's edge. It must be a
photograph's size (≥ 30 % of the width, 10 % of the height, 8 % of the
screen), not crossed by a flat line (a grid of thumbnails is not one
photo), and its tones spread: its four commonest colours cover at most
40 % of it, and it shows ≥ 48 grey levels — so a black-and-white print
counts, which a colour count would not. Measured on real phone
screenshots: photographs 0.03–0.08 and 254–256 levels; text 0.57 and up.
Found in the original, not the thumbnail, whose fills are no longer
exact; stored as `appearance.photo_within` (migration 0032). Cut at full
size with each edge moved to the step with chrome outside and photograph
inside (`rescue::place`): to the pixel losslessly, within a compression
block in a JPEG.

`RescueStore` (new): what is offered — screenshots with a photograph,
active, outside every vault, not yet decided, newest first — and what the
owner made of each (`rescue`). Routes `GET /api/rescued`, `GET
/api/rescued/:id/preview` — **the photograph alone, never the
conversation around it**, which is often what tiered the screenshot
sensitive — `POST /api/rescued/:id` ("Keep it": cut, written to the
library's own `rescued/`, imported as a photo, dated when the screenshot
was taken, remembered as rescued from it) and `DELETE` ("Not a photo").
Both are `rescue:` corrections; undoing a keep puts the kept photo in the
trash and offers the screenshot again. Highlights shows them beside "On
this day" and "Forgotten gems".

Checked: `rescue` unit tests (a chat's photo cut to the pixel, a
conversation alone, a photo viewer between black bars, a burnt-out
window, a black-and-white print, a grid of thumbnails, an avatar, a JPEG
screenshot to within a block), the API (`rescue_tests`: offered, preview
the photo's shape, kept at exactly the photo's size and dated, kept once,
turned down, both undone), and real phone screenshots made by headless
Chrome at 1170 × 2532 of five pages — a chat with the Obamas' Green Room
portrait, a text-only chat, a feed post of Biden's portrait (a smooth
studio backdrop), a photo viewer of the Oval Office, an article with a
byline avatar — and a JPEG of the chat: the four with a photograph
offered, cut within 3 px of where Chrome drew it; the text and the
article not; "Keep it" in the app gave a 708 × 472 photo.

### 45. Nothing brought a forgotten set of photos up unasked — done
Spec §10.4's agent-proactive surfacing ("9 photos of you and your
grandfather you haven't opened since 2019 — album?"), under §6's proposal
discipline: precision over delight, one tap to take or turn down, both
corrections. `tessera-core::suggest` (pure logic over the stores, so the
AI-free MCP server can use it too): **faded** — someone the owner named,
not photographed for two years, eight or more photos none opened here;
**together** — two named people not photographed *together* for two years,
six or more such photos (a tie that has faded — the couple photographed
every week is a life going on, and was the first thing offered before this
rule); **occasion** — a trip, gathering or milestone (never work), eight
or more photos and nine in ten never opened. Only photos taken over a year
ago, active, outside every vault, not sensitive; a set half in albums
already is gathered. Faded people first, then faded ties, then
occasions, the longest forgotten first. `SuggestStore` (new) reads what
the face layer and brain do not: unopened photos, photos in a time range,
which are in albums, and deletes an album a suggestion made once nothing
holds it.

An answer is a correction `suggestion:{key}`, keyed by the set (people by
sharing key, an occasion by its start), so a "no" is never offered again;
"yes" makes a manual album named for it. Undoing a yes takes its photos
back out and deletes the album unless something else is in it or holds it.
Owner: `GET /api/suggestions` (three at a time), `POST
/api/suggestions/answer {key, yes}`, the "Worth gathering" card at the top
of Highlights. Agents: `get_suggestions` (a read, granted by default) —
suggestions read from the face layer only for an agent the owner granted
the face tools — and `answer_suggestion` (a write, off until granted,
attributed to the agent). SKILL.md says how to raise one: one at a time,
in its own words, and act only on the owner's yes.

Found on the way: an occasion's photo range ran 3 ms a time at 50,000
photos because the planner walked the status index; `+status` keeps it on
the capture-time index — all suggestions 0.75 s → 164 ms
(`perf_tests::suggestions_at_50k`).

Checked: store (`suggest_tests`: what is offered and in what order, a tie
still being photographed and a person photographed this year not offered,
opened, sensitive and gathered photos, yes/no/undo, an album added to since
kept on undo), the API (`suggestion_tests`), MCP (`mcp_tests`: people
withheld until granted, the answer denied until granted and attributed),
and a release daemon on the seeded ten-year library: the three people who
fade from it offered, "Make the album" made it, and over MCP an agent got
nothing about people until granted, then the faded tie "Dana & Grandpa
Lou".

### 46. The consent text promised more than the code kept — done

The face consent text (`docs/faces-consent.md`) was read against every
path face data takes — tables, corrections, the agent audit log, the
browser, the share wire, agents' tools and resources, the database file —
and the gaps closed, each with a test:

- **"Permanently deletes" did not.** Deleted rows stay in a SQLite file's
  free space and its write-ahead log; a template deleted at withdrawal, or
  at any re-scan before it, could be read back off disk. Withdrawal now
  deletes with `secure_delete`, then `VACUUM`s and truncates the log; if
  another program holds the file the rewrite is owed and finished at the
  next open (`withdrawal_tests`: the template, the name and the box are
  searched for in every byte on disk; the test fails with the rewrite
  taken out). Checked on a release daemon with the real detector: 19
  templates deleted from the paused screen, a 0-byte log, and neither a
  template nor the name anywhere in the files.
- **Names outlived withdrawal** in suggestion answers (their titles) and in
  the agent audit log (`label_cluster`'s arguments). Both go now; audited
  calls stay on the record with their arguments redacted.
- **A page could read the People screen by DNS rebinding.** A same-origin
  `GET` carries no `Origin`, so only the `Host` says where a request was
  sent; it must now be loopback (`mcp::is_local_authority`).
- **Browsers kept face crops and names on disk.** Every JSON answer and
  every face crop is `Cache-Control: no-store`.
- **An agent could plant a correction the owner's undo would carry out** —
  `face:` with a `before` that files a face into a person, and with it into
  a share. `person:`, `face:`, `faces:`, `suggestion:` and `rescue:` are
  written only by the routes that make them
  (`tessera_core::OWNER_ONLY_CORRECTIONS`).
- **Leaving someone out let a photo through for a moment**, between the
  pass storing a batch's faces and grouping them (see `docs/sharing.md`).
- **The default name of a share of someone was the owner's name for
  them** — which the peer sees. There is no default now; the owner writes
  one.
- **Agents learned about people without the face tools**: by opening a
  person's page on the owner's screen (`navigate_to person:N` confirmed
  they existed), and by opening an album made from a suggestion about
  people, named for them. Both need the face grant now, and every face
  tool, resource and people suggestion also needs faces to be on.
- **Stale consent still served everything, and could not be withdrawn.**
  When the wording changed, the Faces screen said "none is kept" over
  thousands of kept templates, and offered no way to delete them — nor in
  a build without the detector. Faces are now **paused** then: nothing
  scanned, nothing new about people to agents, suggestions or shares; and
  the screen says what is kept and always offers to delete it.
- **The database was readable by others** under a permissive umask (0664
  here). It is created owner-only, and tightened when found otherwise,
  with its log and index; the default data folder is 0700.

The text itself now says what the code does that it did not: photos others
add are scanned; leaving someone out can miss a face; agents granted people
see names and who is in what, and what they read goes wherever the agent
runs; an agent with the owner's browser, terminal or files sees what they
see; backups copy the database; what withdrawal deletes, and what it does
not (albums made from suggestions, share names the owner wrote); and what
"paused" means. Its version changed with it, so nobody's earlier agreement
covers it.

### 47. Face templates sealed at rest, their key in the keychain — done

The owner approved the consent text (the DRAFT line is gone, so its
version changed once more) and asked for the two protections #46 left
open. The first: every face template is sealed — XChaCha20-Poly1305, a
fresh nonce each, bound to its photo — under a 256-bit key the library
never writes to its folder (`tessera-store/src/seal.rs`). The daemon keeps
it in the system keychain through the `keyring` crate, pure Rust, so the
Secret Service needs no C library (`tessera-server/src/keychain.rs`);
`TESSERA_FACE_KEY_FILE` names a key file instead, for a computer with no
keychain. Turning faces on makes the key and reads it back before
anything is recorded; every start loads it; turning faces off destroys it
**first**, so every copy of the database anywhere — a backup, a sync
folder — holds templates nobody can open again. A keychain locked at
start pauses faces (`paused: "key_unavailable"`); turning off still works,
and a key that could not be destroyed then is destroyed at the next start.
A key the keychain lost loses only the templates: the faces the owner
shaped wait as *earlier* faces and are found again, names kept. A library
from before sealing is sealed in place and its clear templates scrubbed
from the file. Only the face pass needs the key: shares by person, the
People screen and carrying people across a new detector never read a
template.

Checked: store (`seal_tests`: ciphertext on disk, nothing written or read
without the key, a wrong key refused, legacy sealed in place, a lost key),
the daemon (`the_face_key_lives_in_the_keychain_across_restarts`: restart,
lost, locked, a leftover key destroyed), and a release daemon against the
real GNOME Keyring: 19 templates all `TFS1`-sealed, the key in the login
collection under a random name, back after a restart, gone from the
keychain when faces were turned off from the screen.

### 48. Anyone on the computer could use the API — done

The second: a login (`tessera-server/src/login.rs`). On Linux every
connection is traced at accept to the account that opened it
(`/proc/net/tcp`), and one from another account is refused outright. Then
a random token in `api.token` (0600) signs requests in — `Authorization:
Bearer` for agents and scripts, or a cookie (`HttpOnly`, `SameSite=Strict`)
the browser gets by spending a **one-time code**: `tessera open` reads
`login.code` and opens `/login#<code>`, so the token itself is never on a
command line, which every account can read; the app takes the code out of
the address bar and history at once, and a used code signs nobody in. The
app's own files and `/api/health` need no login; everything under `/api`
and `/mcp` does. A browser not opened that way sees "Tessera is locked",
with a field for the token. `tessera token` prints it for an HTTP agent
harness. Checked: `login_tests` (401 without, Bearer and cookie in, codes
spent once, a real socket traced to this account, an untraced one
refused) and on a release daemon in headless Chrome: locked, signed in by
the launcher's link (the link checked with a stand-in `xdg-open`: the code
on its command line, not the token), the cookie invisible to script.

Not covered: the Tauri shell loads the app from its own origin, so the
cookie (same-site only) does not reach the daemon from it; it would have to
pass the token. And another account cannot be told apart on a system
without `/proc/net/tcp` (macOS, Windows), where the login alone keeps it
out.

### 49. One login token let any agent be any agent — done

With #48 every HTTP agent signed in with the owner's one token and named
itself in `X-Tessera-Agent` — so a harness given the token could call
itself whichever agent the owner had granted the face tools. Each agent
now has a sign-in of its own, made on the Agents screen and shown once
(`POST /api/mcp/tokens`; migration **0033** keeps a BLAKE3 hash, never
the token). A token makes a harness *that* agent: naming another in the
header is refused, as is using another agent's session; it reaches `/mcp`
only — the rest of the API is the owner's screen, with no grants of its
own; and signing it out locks it out from the next request. The owner's
token still opens everything, for their own scripts. Checked:
`login_tests::an_agent_signed_in_as_itself_cannot_borrow_another_agents_grants`,
and on a release daemon: the sign-in made from the Agents screen in
headless Chrome, then over HTTP refused on `/api/people` (403) and as
another name (403), connected as itself, absent from the database file,
and refused after sign-out (401).

The consent text gained the sentence the owner approved — "Templates are
stored encrypted, with their key in your system keychain, which turning
faces off destroys." — so its version changed and it is agreed to again.

### 50. A sensitive photo could never be shared, nor un-marked — done

Spec §9.1: sensitive is excluded from every grant *unless explicitly
added*, and tiers are automatic *and overridable*. Neither half existed:
no share could carry a sensitive photo, and the owner's screen had no way
to say a photo is not sensitive (only an agent's `set_sensitivity` did).

- **Sent on purpose.** `Scope.sensitive` lists sensitive photos the owner
  chose for one share; `policy::admits` lets exactly those through, and
  `policy::sensitive_held` tells the share form which the scope holds
  back. The form shows them blurred, "held back", and a tap sends one.
  `grant` refuses a choice the scope does not take in, an ordinary photo,
  or a vaulted one. The choice is in `Scope::key`, so a relay never seals
  it under another share's keys (`tessera-share/tests/sensitive.rs`).
- **Overridden on the photo.** `PUT /api/photos/:id/sensitivity` and a
  control on the photo's screen; the owner's word is a `sensitivity:`
  correction (owner-only — undoing it changes what shares hold), undone
  back to the tier before, and the OCR and appearance passes no longer
  promote a photo the owner tiered (`store::owner_tiered`;
  `ocr_pass_tests::the_owners_not_sensitive_holds_against_a_reread`).

Checked on two paired release daemons in headless Chrome: an album of
three with one marked sensitive previewed as two, the sensitive one shown
blurred and held back; chosen, the preview said three; shared, the
spouse's hub listed three, and the share read "Insurance · 🔒 1 sensitive
photo you chose".

Also fixed on the way: the face-share note still said a share of someone
is named after them unless renamed (no longer true since #46), and the
doc comment of `BrainStore` had come to describe the owner-only list.

### 51. A share could only be stopped and made again — done

Changing what a share holds meant revoking it and granting a new one: the
peer saw a share vanish and another appear, and the owner had no way to
know what they would lose. Now "Change…" on a live share opens the share
form filled in with its scope (`draftOf`), and says before saving what the
peer would gain and lose — "Spouse would gain 0 photos and lose 2 photos —
1 in all. What they already received stays with them." `PUT
/api/share/shares/:id/scope` runs `policy::edit`, which holds a change to
every rule a new share is held to (`grant` and `edit` now share one
`check`), keeps a contributing share's landing album while the scope still
takes it in, and refuses a space's member shares. The relay needed nothing
new: collections are filed by scope, so the share moves to its new
collection and the old one is taken back when nobody holds it
(`tests/edit.rs`, live and through a relay with the owner offline).
Checked on two paired release daemons in headless Chrome: changed from
"Insurance" to "Portraits", the spouse's hub listed one photo.

QR pairing, next in line, waits for the phone app: an invite was already
made to fit a QR code (base32, alphanumeric mode), but nothing here could
read one — the companion app is Phase 3, and Firefox on Linux has no
barcode reader.

### 52. Originals came only when opened — done

A peer could look through a share with its owner offline only as far as
the relay allowed: previews were collected, originals fetched on demand.
With the relay down too, an original never opened before could not open
at all. Now a share that carries originals can be kept here: a switch
under the share, stored in the mirror, makes every sync collect its
originals ahead (`SyncReport.originals`); off, the originals only it
kept go and the previews stay. See `docs/sharing.md`, "Kept offline".
Found on the way: the screen showed "0 of 2 here" after the relay had
already delivered both, because nothing looked again — it now does,
every few seconds, while any are still missing.

### 53. "Decentralized" leaned on one company's servers — done

The owner: *this project is supposed to be inherently decentralized* — so no
project-hosted relays (the spec's Together tier), and nothing else central
either. Checking turned up that the internet setting used iroh's `N0`
preset: Number 0's DNS server to find every hub, Number 0's relays to cross
routers. Now hubs and relays are found through the BitTorrent Mainline DHT
(by their relay: a DHT record names only that, never an IP address — this
entry did not say so, corrected 2026-12-08)
and mDNS (`iroh-mainline-address-lookup`, `iroh-mdns-address-lookup`, both
n0's open crates for iroh 1.x), connect directly, and use an iroh relay
only when the owner names one (`TESSERA_NAT_RELAYS`). The cost, said in
`docs/sharing.md`: two hubs behind routers that will not open a port meet
only through a relay — the owner's mailbox relay, or an iroh relay they
name. Checked on the internet setting with release builds: paired and
shared live, the relay reached by key alone, no TCP connection held by
either daemon. README and the package's README no longer promise project
relays.

### 54. Two hubs behind closed routers could not meet live — done

With no third party's relays (#53), two hubs whose routers both refuse a
direct path could share only through the owner's mailbox. The owner: yes,
let the Tessera relay carry live connections — *and make it just work*.

`tessera relay` now runs iroh's relay server (`iroh-relay`, `server`
feature) beside the mailbox, on TCP 3340, and says where: the address it
finds for itself, a public one first (`--host` when it is behind a
router, `--live-port`, `--no-live`). A hub asks its relay (`Request::Live`,
answered `None` by older relays), checks the port answers from here, and
makes it its home relay — every relay turn, so nothing is set and a moved
relay is followed. Every hub on the internet setting speaks relays with an
empty list of its own, so a peer dials whichever relay the hub's address
names — learned from the invite or the DHT. No domain and no certificate:
the hop is plain HTTP, and what crosses it is the two hubs' own QUIC.
A relay kept for named owners admits owners, the hubs they let in, itself
(its mailbox is reached through it too — the first version shut it out,
which `tests/live_relay.rs` caught), and newcomers while an owner's invite
is open (`Request::Expect`, sent by `Hub::invite_carried`).

Checked: `tests/live_relay.rs` with every endpoint reachable only through
the relay (`Network::Relayed`) — paired, listed, fetched the original
byte for byte; a newcomer refused nine times with no invite open, in once
invited — and with release binaries on the internet setting: the relay
said where it carries connections, the owner took it as its home relay
unasked, its invite named it, and the peer, with nothing set, paired.

### 55. The hop to the relay was plain HTTP — done

The owner: *make communication between them secure.* The live relay's hop
(#54) was plain HTTP: the content was the hubs' own end-to-end QUIC, but
anyone on the path saw which keys talked, and could stand in for the relay
to drop traffic. Now the relay serves TLS with a certificate it makes once
and keeps (`live-cert.der`, key 0600), and hubs trust it by fingerprint,
learned only through authenticated channels — the relay address the owner
pastes now ends `#<fingerprint>`, the relay answers `Live` over its own
key, invites carry the inviting hub's relay (`Invite.relay_tls`), pairing
carries the redeemer's (`Request::Pair.relay_tls`), each hub vouching only
for the relay its own address names. `PinnedVerifier` refuses any other
certificate for a vouched host and checks unvouched hosts against public
CAs, so a self-signed stand-in is refused everywhere.

Checked: `tls` unit test (kept certificate, wrong fingerprint refused, per
endpoint), `tests/live_relay.rs` (paired and fetched over TLS through the
relay; a hub given the same invite *without* the fingerprint refused the
relay — on a relay that admits anyone, so the certificate check alone), and
release binaries: plain HTTP to the port fails, HTTPS fails an ordinary
check, the certificate served is the stored one, and two hubs paired with
the invite vouching for the relay.

### 56. A relay at home could not be reached without a forwarded port — done

`tessera relay` now asks the router to forward its live port (UPnP,
NAT-PMP or PCP, through iroh's `portmapper`, which renews it) when the
machine has only a local-network address, and advertises the router's
public address and outside port. Untried against a router that answers —
the one here answers none of the three; the relay falls back to saying how
to do it by hand. See `docs/sharing.md`, "A relay at home asks its router".

### 57. One relay, and a second never caught up — done

A hub may name several relays; each is published to and recorded on its
own (migration 0034), peers fall back through the list, live connections
go through all of them, and a relay that does not answer is skipped for
thirty seconds instead of waited on twice per request (the fallback test
went from 180 s to 16 s). Fixed on the way: a relay that replaced another
was never sent what the first already held. See `docs/sharing.md`,
"Several relays, every one kept whole".

### 58. Hubs behind routers could no longer meet directly — done

Dropping Number 0's relays (#53) also dropped the service that told a hub
the address the internet sees it at, which two hubs behind routers need to
meet directly — so they met through the relay instead. `tessera relay` now
answers that question itself (QUIC address discovery, UDP 7842, the same
pinned certificate as the live port; `--no-discovery` to turn it off), and
hubs ask the relays they are carried through. Found on the way: a relay
that asked itself would have counted as answers in its own numbers. See
`docs/sharing.md`, "No one in the middle".

### 59. Pairing by QR code and by four words — done

The spec's pairing is "QR code or short-lived pairing string". An invite
now also shows as a QR code, which the other hub reads from its camera or
from a picture, and as four BIP 39 words to read aloud: the first two find
the inviting hub through the Mainline DHT, the four are a SPAKE2 password
under which the invite is handed over (three tries a code, each audited).
All three forms are one invite, so it still works once. Checked against a
local DHT in the tests, and on the real DHT between two release hubs in
headless Chrome: the words came in under two seconds, and typing them on the
other hub paired the two. The QR code is dense — an invite carries its
hub's addresses — but read back exactly. See `docs/sharing.md`, "Pairing,
not accounts".

### 60. A pairing anchored to a person — done

The owner says which named person a paired hub is (or no one); a hub named
like someone is asked about. Face-layer data throughout: named by person
key, hidden and refused while consent is not current, never sent or told to
an agent, forgotten on unpair, deleted and scrubbed with faces. The consent
text gained four clauses saying so; the owner approved them and the DRAFT
line is gone again. Its version changed, so every library asks for faces
consent again before anything about people runs. See `docs/sharing.md`,
"Whose hub it is".

**Phase 4 is complete.** Against the spec's row: pairing (invite, QR, short
code, anchored to a person), grants (role × content × memory × scope −
exclusions), vault and sensitivity enforcement, the per-peer audit,
`mcp_exposure` (the agents switch), encrypted collections, revocation,
shared spaces and their first artifacts (stories), the circles with their
time scrubber, rediscovery, and faces stripped from every payload. "Together
tier ships" is answered by the owner's principle instead (see *No one in
the middle*): no project-hosted relays, so sharing through one's own relay —
or a friend's — is the whole of it, free. What `docs/sharing.md` still lists
under "not built" are limits chosen and written down, not Phase 4 work left.

### 61. Faces are the owner's; only sharing people asks — done

The owner's call (2026-11-04): using Tessera on one's own computer asks no
consent — "only if they were sharing" — and consent once given is never
asked again because a library restarted or its wording changed. And
protection is not the reason for the gate: "Securing and protecting
local-only facial recognition data is extremely important, but I want all
data in this software just as secure and protected."

- **On by default.** Faces run at every start unless the owner turned them
  off (`library_meta.faces_off_at`, written by `forget_faces` in the same
  transaction as the delete). The detector loads in the background, so the
  first start's model download holds nothing up (`paused: "loading"`), and
  under the pass lock, so a turn-off during the load always wins.
  `POST /api/faces` turns them back on — one press — or tries again.
- **Off stays off.** Turning off deletes everything as before — key first,
  then every face, name, anchor, agent record and the agreement, then the
  rewrite — and now is remembered across restarts.
- **Sharing people asks, once.** `docs/faces-consent.md` is now the
  agreement to share people: a share or space that takes someone in, a new
  member of a space of someone, and agents granted the face tools wait for
  it (`may_share_people`). It is asked on the Faces screen or inline where
  it is needed — the share form, a new space, adding a member, the agent's
  face tools — and kept until faces are turned off. Its version is recorded
  but never compared: a later edit does not ask again. Leaving someone out
  never needs it.
- **What faces do here** is `docs/faces.md`, shown on the Faces screen: the
  same promises the consent text made — what is kept, why, where, how long,
  what turning off deletes — with "agreement" taken out.
- Local uses — suggestions about people on the owner's screen, whose a hub
  is, a person's hubs — need faces on and nothing more.

The spec's "opt-in, off by default" (Design Law 7) and "the owner is an
Illinois user" were corrected to match. Tests: `faces_are_on_without_asking_and_off_stays_off`,
the face-key restart test (now starting faces unasked), the store's
`turning_faces_off_destroys_every_face_and_name_and_stays_off`, and the
agent, share, space and anchoring tests under the new gates.

### 62. Everything at rest as protected as faces — done

The owner's rule: all data as secure as face data. The library database is
encrypted whole (SQLCipher, bundled with a vendored OpenSSL), thumbnails are
sealed and namelessly named, the hub key moves into the database, every delete
overwrites (`secure_delete`), the log is emptied every five minutes, and every
model is fingerprint-checked. The key is the owner's 24 recovery words, chosen
(option 1 of three) so they open any backup ever made: the key never changes.
A library whose key is not here starts locked and opens with the words; one
whose keychain cannot keep a key stays unencrypted and says so rather than
lock its owner out. See `docs/security.md`, including what it does not cover
yet — photo files Tessera stores itself (received, mirrored, rescued, edits).

Tests: `library::tests` (a new library encrypted and a backup restored
elsewhere with its words; a library from before encrypted whole with search
intact and its file overwritten; no keychain → unencrypted, then encrypted;
an encryption cut short finished or redone), the words parsed however typed
and a swap caught, sealed files and thumbnails, fingerprints. End to end on a
release build: a library from the previous build encrypted on start (header
random, its names gone from the bytes, ten thumbnails sealed, the hub's
identity kept), then a copy restored into an empty folder with an empty
keychain — locked, unlocked in the app with the words typed in capitals, the
name given before the backup there.

### 63. Faces follow the law where the owner lives — done

The owner's choice (2026-11-04): ask where the owner lives; in Illinois faces
start off, and "place the responsibility on the user to get the consent".

- **Where you live**, asked once in the app (a guess from the time zone only
  where one is safe — never in the Americas, where it cannot tell Illinois
  from Texas). Until it is said, no photo is scanned (`paused: "region"`), and
  every screen says so. Changeable; moving to Illinois stops the detector.
- **Illinois**: off until the owner confirms `docs/faces-illinois.md` — that
  getting each person's written release is theirs to do, that they keep the
  releases and forget whoever asks. Recorded with its version and time;
  deleted with the rest when faces are turned off, so turning them on again
  there asks again.
- **Retention schedule**: people never named are destroyed three years after
  they were last found (or one, the owner's choice), checked every six hours
  under the pass lock. Photos stay scanned, so they are not found again until
  a new detector reads them.
- **Forget a person** (their page): every face, the name, their key, the hubs
  said to be theirs, the corrections and suggestion answers naming them, and
  what agents asked about them. **Export** what is known of them as JSON —
  never a template or a face position.
- **The record of destruction** (migration **0036**): dates, reasons and
  counts, never a name; kept through turning faces off, as proof.
- **`docs/biometric-policy.md`**: the published retention and destruction
  policy, shown in the app.
- The share form says that showing photos of someone needs their consent in
  some places (right to one's image).

`docs/compliance.md` is the checklist for the rest — what is done, what the
enterprise tier needs, and what has to be settled before selling.
Test: `faces_follow_the_law_where_the_owner_lives_and_keep_their_schedule`.
On a release build: a library from before waited for its region, paused in
Illinois with its 19 faces kept, and ran again once the owner confirmed.

### 64. Federated MCP passthrough and the cross-hub graph — done

Phase 5's first part (owner's pick, 2026-11-09). Built on the passthrough
that already searched and looked (`Ask`, `Look`):

- **`Summary` on the wire** and `get_peer_summary`: a share in sum — count,
  span, photos a month; places and busiest days only at `facts`. From
  `entries`, so never more than a list; refused when agents are not let in;
  in the owner's audit.
- **`search_everywhere`**: this library (under `search_photos`'s grant) and
  every share open to agents, answers apart by owner; times-only shares
  skipped and said so.
- **`list_hubs`**, the hub directory: paired hubs, what is shared with each,
  their spaces — local, nothing sent; whose each is only for an agent that
  may be told about people (`sees_people`).
- **Cross-hub circles**: `/api/circles` carries `hubs` (with the anchored
  person while faces are on) and `spaces`; the GUI hangs each hub on its
  person's circle and joins a space's hubs with a dotted line.

No one's people or graph crosses the wire: the cross-hub graph is this
hub's knowledge of its pairings, not a merge of two face layers.
Tests: `an_agent_reads_a_share_in_sum_only_by_what_it_carries`,
`search_everywhere_asks_each_place_and_keeps_the_answers_apart`,
`a_peer_summary_and_the_hub_directory_are_granted_like_the_other_peer_tools`,
and the server's passthrough, anchoring and space tests.

### 65. Nothing the library knew could be taken out, or vouched for — done

Phase 5's second part: exports and content receipts (spec §13.2, §14.1;
`docs/exports.md`). New crate `tessera-export`, zero AI.

- **Receipts.** Every photo gets the hub's signed word — this content, taken
  in at this time (`receipt`, migration 0037; signed first in every
  enrichment slice, microseconds each). A photo's panel checks it against the
  file on disk and says when the file changed or went. `/api/receipts` gives
  the Merkle root of all of them: one number that fixes every receipt in time
  and says nothing about any photo.
- **Exports.** `captions.jsonl`, `graph.jsonld`, `questions.jsonl`,
  `corrections.jsonl`, `receipts.jsonl`, optional originals — under a
  manifest naming every file by hash, signed by the hub, carrying the use the
  owner allows. Written beside the library; the daemon takes no destination
  and sends nothing. "Check it" re-verifies every byte.
- **What stays home**, decided in one file: anything in a vault (open or
  not); sensitive photos unless ticked in, and with them any summary written
  over one; the whole face layer; paths and coordinates; stand-in captions;
  an original whose file is no longer what was imported.

Run for real on twelve pole photos, which turned up what the tests had not:
the graph file said "0 records" while holding twelve photos, and a build
with no description model wrote three empty files without a word. An empty
dataset is now not written, and the screen says which and why.

Tests: `an_export_is_what_the_library_knows_and_checks_out`,
`the_vault_never_leaves_and_sensitive_only_when_told`,
`a_stand_in_caption_is_not_exported_and_a_changed_file_is_not_copied`,
`an_export_is_made_listed_checked_and_deleted`,
`every_photo_gets_a_receipt_that_notices_a_changed_file`.

Not built: C2PA manifests (with Studio), anchoring the root to a public
timestamping service (the owner should pick where one hash goes), inclusion
proofs, a receipt in MCP's `get_photo_details`. An exported original carries
whatever is in its pixels and EXIF — a pole photo's burnt-in coordinates
included; only the datasets leave coordinates out.

### 66. Nothing could make a picture, and nothing would have said it was made — done

Phase 5's third part: Studio and C2PA (spec §11, §14.1, Design Law 8;
`docs/studio.md`).

- **The honesty layer first.** A derived photo now records what made it,
  whether a trained model generated any of it, and whether its file carries
  a credential (migration 0038). Tiles are badged everywhere photos are
  listed; shares carry `made` at every level; exports keep a generated
  picture out of the caption set. **Generated is for good**: anything made
  from a generated picture is one.
- **C2PA.** Every kept draft — a caption as much as a Studio result — is
  written with a signed manifest inside the file (`c2pa` 0.92, pure-Rust
  crypto, no network features). The library signs with a certificate it makes
  for itself over the hub key, so a paired hub's credential reads "signed by
  Laura's library". `GET /api/photos/:id/provenance` reads any file's.
- **Studio.** The `Studio` seam in `tessera-ai`, and `PixelStudio` — restore,
  five styles, expand — which is arithmetic and says so (*edited*). Drafts
  ride the existing preview/keep flow; three MCP tools (`restore_photo`,
  `stylize`, `expand_photo`), off by default, in their own category.

What running it on real pole photos turned up:

- The draft was drawn **under** the photo panel, so "Draft" appeared to do
  nothing; and with a 12-megapixel draft the picture was 3000 px wide and
  pushed Keep and Discard off the screen. (The second was true of caption
  drafts since they were built — only ever tried on 480-px test images.)
- Keeping an edit of `MAW_322_….jpg` invented a ticket asset called
  `MAW_322_… (EDITED)`: the capture-app rule did not see through Tessera's
  own suffix. A copy is now a photo of what its original is of.
- A "sketch" style that was noise on foliage: reworked, then renamed **ink**,
  which is what it is. Poster was a speckle of three channels rounding
  separately; it now steps lightness and keeps colour.
- Writing the tests found the washing-out hole: a plain filter over a
  generated picture came out labelled *edited*.

Release build, 12 MP: restore 1.0 s, poster 1.5 s, ink 1.1 s, expand 2.1 s.

Tests: `a_made_picture_says_so_under_the_hubs_own_key`,
`a_picture_changed_after_signing_no_longer_holds`,
`the_owner_restores_a_scan_and_the_kept_copy_says_what_it_is`,
`a_generated_picture_says_so_everywhere_for_good`,
`studio_asks_for_one_thing_and_refuses_what_it_cannot_do`,
`an_agent_uses_studio_only_once_the_owner_turns_it_on`, the studio unit
tests, and the two-hub share test.

**A generative provider**, behind the `studio` feature: Stable Diffusion 1.5
image-to-image on candle (`DiffusionStudio`) — watercolour, oil, pencil,
storybook. Weights pinned by SHA-256 and fetched on first use, not at start;
prompts fixed in code, never typed. Proven through the live daemon: 196–220 s
a picture on this CPU, kept, credential intact, labelled generated. Running
it showed why the label matters (a second pole came back as tree trunks, a
pencil drawing grew palm trees) and two faults: at strength 0.55 it kept too
little of the photo (now 0.45), and "pencil" came out in colour until the
model was handed the photo in grey.

Not built: generative **restoration and outpainting** (an inpainting model;
restore and expand stay with the pixel provider, which invents nothing), and
**composites**, which need that model, the face layer, and their own answer
to whether a person may be put into a picture.

### 67. Tessera shipped models, and fetched them by itself — done

The owner's call (2026-11-16): *users add their own AI "brains" to get AI
capabilities* — a local model or a cloud service, their choice per capability,
with an emphasized warning before anything but a local model sees their photos,
vaults above all. `docs/brains.md`.

- **No AI by default.** The daemon starts with every AI slot empty
  (`AppState::without_brains`); descriptions, text, tags, search by meaning,
  faces and painting are off — said in the header, the enrichment strip and the
  Faces screen — until a brain is added. Nothing is downloaded at start: a local
  model loads only from disk (`present()` looks, never fetches), and is fetched
  only when the owner presses *Get it* after seeing size, publisher, licence.
- **Brains** (`tessera-core::ai_brain`, migration 0039): a local model, or a
  service in the OpenAI-compatible or Anthropic dialect
  (`tessera-ai::service`), its key in the system keychain. Providers sit in
  runtime-swappable slots; assigning or removing takes effect at once.
- **Where it really runs**, found out: loopback / private network / internet,
  and — because every Ollama model on this machine turned out to be a
  `-cloud` model answering on `localhost` — Ollama is asked, and a model with a
  `remote_host` is placed on the internet.
- **The warning**, server-enforced: a brain off this computer is assigned only
  with the current warning's version; sensitive photos (with screenshots and
  documents, which are only known once read) and vaults (open ones only) are
  separate tick-boxes, off by default; the work lists exclude what is not
  ticked (`reach_sql`); every photo handed over is recorded (`ai_send`), shown
  on the Brains screen, the photo's panel, and as ☁ in the header.
- Pictures sent are re-encoded from pixels at most 1568 px — no EXIF, no name.

Found while building it: `start_enrichment` started a new worker on every call
when one was already running (the cell was offered a worker it then dropped,
with its thread still going). Harmless while the daemon called it once; with
brains, two workers would send every photo twice. Now `get_or_init`.

Measured against a vision model already on this machine (Qwen3.6-35B-A3B under
llama-server, as a service on this computer): it read a pole photo's stamped
overlay line for line — the "Index number" ocrs had read as "naexnum" — at
about two minutes a photo; tags in five.

Tests: `a_library_starts_with_no_ai_and_says_so`,
`a_brain_on_this_computer_needs_no_warning_and_reads_everything`,
`a_brain_off_this_computer_waits_for_the_warning_and_takes_only_what_was_ticked`,
and `service` unit tests (addresses, what is sent, reasoning stripped).

Not built: search by meaning or painting through a service; spotting a local
server that forwards elsewhere other than Ollama.

### 68. A service brain meant knowing an address — done

The owner's call (2026-11-16): every model provider can be signed in to and
used as a brain. A catalog of twenty-nine providers by name (and any other by
address), and a sign-in step that checks the key with the provider and lists
its models (`docs/brains.md`, "Signing in to a provider"). Checking the
addresses for real turned up what a from-memory list would have hidden: seven
providers hand their model list to anyone, so "signed in" would have been
claimed for a wrong key — the list is now asked for a second time without the
key, and the screen says when a key is still unchecked; and two list nothing
at all. Test: `signing_in_checks_the_key_and_lists_what_it_may_use`.

**And by subscription** (same day): a plan has no key, and no provider lets
another program sign in as its subscriber — Google suspends accounts for it,
so there is no Gemini route. What they do ship is their own app, so a
subscription brain runs it: Claude Code for a Claude plan, Codex for a ChatGPT
plan (`apps.rs`), held to the one picture, sign-in never seen. Tests:
`claude_code_is_asked_about_one_file_and_may_read_no_other`,
`codex_is_given_the_picture_read_only_and_its_last_message_is_the_answer`,
`an_app_that_is_signed_out_says_how_to_sign_in_and_nothing_is_guessed`.

**Then the owner's terms for it** (same day): signed in from Tessera, for
Tessera only, and the model sees only what Tessera hands it. Each app gets a
private home in the library and is signed in from the Brains screen, apart
from the owner's own sign-in; every question runs under bubblewrap with one
picture in view. Test: `a_confined_app_sees_its_one_folder_and_nothing_of_the_owners`
— which failed first, on a sandbox that exposed `/`. Hermes-style direct
sign-in for Claude and Gemini is not built and will not be: both providers
forbid it and suspend accounts. Grok, Nous Portal, Qwen, MiniMax and Copilot
sign-ins need Tessera's own registration with each provider.

### 69. Three gaps left by the brains work — done

- **Search by meaning had no service route.** It now works over each photo's
  words through a service's embedding model (`words.rs`), re-embedding a photo
  when its words change. Test:
  `a_service_searches_by_meaning_over_what_the_library_knows_in_words`.
- **A second brain at a provider wanted the key again.** One sign-in now
  serves every brain at an address; the key goes when the last of them does.
- **"Signed in" overstated Codex.** It says a sign-in exists, not that it
  works; the label now says so.

### 70. "Give it room" filled the room with a blur — done

Studio's expand now paints beyond a photo's edges with Stable Diffusion 1.5
inpainting (`DiffusionStudio::expand_by_painting`), when the painting brain's
inpainting file is on this computer; the photo itself is laid back over the
middle from the original. Result labelled generated. Proven on one real pole
photo (`examples/studio_demo … expand:16:9`, 209 s). It extended the photo's
burnt-in map inset as scenery — noted in `docs/studio.md`.

### 71. Photos the library kept itself were not encrypted — done

The database and thumbnails were sealed (#62); photos with no home but the
library's folder were not: sent by peers, collected from their shares,
rescued from screenshots, drafts and committed edits. Now each of those
folders is sealed in an encrypted library (`tessera_core::sealed::seal_folder`,
`read`, `write`, `shred`; `tessera_server::held`): what is written there is
encrypted under the file key and named by a keyed hash, and every reader of
a photo opens it — so decoding, hashing, serving, sharing, exports and
Studio read one way. Files from before are sealed at the next start, before
any pass reads them. Tests: `held_tests.rs` (drafts and edits sealed and
still served and thumbnailed; earlier files sealed and moved, markers left;
an unencrypted library left plain), `sealed::tests`.

### 72. A shared original told the exact spot it was taken — done

The memory dial tells a peer at most the town; the original file told them
the GPS position to a few metres. Every original that leaves now has its
location removed in place (`tessera_index::location::strip`, through
`policy::original_to_send`): EXIF GPS wherever it sits, XMP `GPS…`
properties, a motion photo's movie location — length and pixels unchanged,
the result checked and refused if anything still says where. Kept only
when the owner ticks "originals keep where they were taken" for a share or a
space (migration 0040, `PUT /api/share/shares/:id/location`,
`/api/share/spaces/:id/location`). On the relay, kept originals are a
collection apart, and stripped ones are named apart, so the originals
already there are replaced. Tests: `location::tests` (JPEG + XMP, TIFF/RAW,
HEIC without its marker, PNG checksum, motion photo, refusal),
`a_shared_original_leaves_without_where_it_was_taken` (two hubs, the real
EXIF fixture). Surveyed on the owner's own field photos — see the
`location_survey` example.

### 73. The right to one's image was said only for shares of someone — done

Every new share that carries pictures now says, in the form, that in some
places showing photos of someone needs their consent.

### 74. Phone photos only arrived through a folder something else synced — Phase 3, part 1: done

Phase 3 (spec §5.3, §16) starts on the library's side. A phone is now
another iroh node, paired once and known by its key — not a peer: it sees
nothing, it only sends. New crate `tessera-sync` (ALPN `tessera/phone/1`):
`PhoneInvite` (prefix `TESSERAPHONE1`, so it cannot be taken for a peer's),
`Desk` (the library's side, mounted on the hub's own endpoint through
`Hub::start_with`), `PhoneLink` (the phone's side). The phone asks "have
you these?" by BLAKE3 hash, a thousand at a time; only what the library
lacks is sent, in 2 MB chunks, each written before it is acknowledged, so a
send cut off goes on from the last chunk; the finished file is checked
against its hash and kept byte for byte under `phones/<phone>/`, then taken
in like a watched folder's file. Sealed in an encrypted library — chunks
waiting too — and `phones/` is one of `held::folders`. What a phone sent is
remembered by content (migration 0041 `phone`, `phone_sent`), so a photo
the owner deleted is not sent again. Unfinished sends are let go after 14
days. API: `GET /api/phones`, `POST /api/phones/invite` (invite + QR SVG,
ten minutes), `DELETE /api/phones/:id`. A Phones screen in the app. Tests:
`tessera-sync` (invite, names, chunks; `phone_to_library`: pair, send only
what is new, resume, one-use invites, strangers refused, a damaged photo
not kept, sealed, swept), `phones_tests` (through the daemon's API), store.
The whole sharing stack, `tessera-sync` included, cross-compiles for
Android arm64 unchanged.

### 75. The phone had no core to run — Phase 3, part 2: done

`tessera-mobile-ffi` (library `tessera_mobile`, UniFFI 0.33): what the
Android app calls, the same Rust as the library's side. `PhoneCore` keeps
the phone's key, the library it is paired with, and a hash of every photo
against its size and date (read once; the library asked about it once);
`sync` hashes what is new, asks about what the library is not known to
have, sends what it lacks newest first, stops between photos when told
and says what is left, and forgets a library that unpaired it. Photos
cross as detached file descriptors. `read_qr` reads the pairing code from
a camera frame in Rust (rqrr) — no camera-vendor library. Cross-compiles
for arm64 phones and the x86_64 emulator (NDK r29, API 26); Kotlin
bindings generated. Tests: `phone_core` (a real library on loopback: pair,
send, restart and read nothing twice, a deleted photo counted, unpaired;
stop and resume; a QR code read from a drawn camera frame).

### 76. There was no app to put on a phone — Phase 3, part 3: done

`apps/android`: a Kotlin shell over `tessera-mobile-ffi` (JDK 21, Gradle
9.9.3, AGP 9.5.3, compileSdk 37, targetSdk 36, minSdk 26). Pairing by
scanning the Phones screen's code — frames read by the Rust core — or by
pasting it. Sends through WorkManager on Wi-Fi while charging by default:
every six hours, within a minute or so of new photos (a MediaStore content
trigger, re-armed after each send), or now. Originals byte for byte through
`ACCESS_MEDIA_LOCATION` + `setRequireOriginal`; photos opened as detached
file descriptors; Android's multicast lock held while sending, for mDNS; no
cloud backup of the app's data. `build-core.sh` builds the core and its
bindings before every Gradle build, copying only the core (iroh's own
cdylibs are not wanted).

Found by running it on the emulator against a live library, and fixed:
- **The pairing code was 831 characters**, a dense QR code: the invite was
  base32 of JSON (the secret as a list of numbers, every address wrapped).
  Now a few bytes end to end — 247 characters for the same invite.
- **A restarted library answered on a new port**, so the address a phone
  kept went stale and only mDNS could find it again — which a router that
  drops multicast stops. The library now asks for the port it had
  (`hub.port`; `tessera_relay::bind_on`, any port when that one is taken):
  phones and peers alike find it where they left it.
- An error field called `message` collided with Kotlin's
  `Throwable.message`; it is `why`.
- "Send now" was ignored while an earlier one waited to retry.

Tests: `tessera-relay` `port` (the port asked for, another when taken);
invite round trips with every kind of address and a pin, a dozen
addresses under 260 characters; a code read from a 1280×960 frame turned a
quarter, in greys on a textured background.

### 77. The app had not met real hardware — done

Run on a Samsung Galaxy Tab S2 (SM-T813, LineageOS 22.2, Android 15) over
home Wi-Fi, against a throwaway library on the owner's Linux computer, with
synthetic test photos only. Pairing by pasting took 0.1–1.2 s; the first
send — three photos, 7.4 MB, one of 5.5 MB — took about 24 s, hashing
included, and every photo arrived byte for byte with its GPS; "Select
photos" access sent only the photos chosen; unpairing, a fresh install and
pairing again sent nothing twice; the new-photo trigger ran a minute after a
photo appeared, as set. Found, and fixed:
- **The computer's firewall kept the phone out.** ufw, on by default on
  many Linux desktops, dropped the phone's first packet to the library's
  port: a phone dials, so nothing on the computer had asked for it (a peer
  dialling the library is kept out the same way). The emulator never
  showed it: its traffic reaches the computer from itself. The Phones
  screen and the startup log now give the UDP port and, when ufw is on, the
  command that lets it in; the app's "could not reach" says to look there.
- **Scanning crashed the app** on a build with no working camera (the
  system listed none): CameraX failed to start, and nothing caught it. The
  scanner now tries the front camera when there is no back one, and falls
  back to pasting.
- **The photos question never came** after pairing: notifications and
  photos were asked for at once, and Android asks one thing at a time.
  Photos are asked for once notifications are answered.
- **Pairing showed nothing** while it ran — up to 20 s when the library
  cannot be reached — and the app logged no reason when it failed. It now
  says "Pairing with the library…" and logs each outcome (tag `Tessera`).
- "Last send just now" stayed "just now" while the screen was open.

Seen, not changed:
- **Twice, with the firewall open, pairing failed and nothing said why.**
  The library had run overnight; the app had started just after the tablet
  rebooted. After the library was restarted and the app reinstalled it
  paired at the first try, and every time after. Which of the two mattered
  is not known: the app logged nothing then; it does now. Watch for it.
- **Plugged into a computer at 100 %, the tablet never counted as charging**
  for Android's job scheduler ("Power connected: false" while the battery
  service said USB powered), so sends waiting for charging did not start.
  The app could say what a send is waiting for.
- **Changing a send setting drops a new-photo trigger already fired** (the
  waiting job is replaced): a photo taken just before waits for the
  six-hourly send.
- **That ROM's photo picker dropped every injected touch** ("untrusted
  touch due to occlusion" by a dim layer), and was driven by keyboard; a
  finger may fare the same. A ROM matter, not the app's.

### 78. Addresses left in the DHT, and an app no one could install — done

The owner's calls (2026-12-12), from the round before:
- **A pairing code no longer leaves a hub's IP addresses** when the hub is
  reachable through a relay: its record names the relay and the
  fingerprint of the certificate it serves, and nothing else
  (`code::record`). The other hub needs that fingerprint to talk to a relay
  with a certificate of its own — without it the exchange fails, as
  `tests/live_relay.rs` showed with it taken out — but anyone told the first
  two words can write the record, so it is trusted only for the code's one
  exchange, from an endpoint and key made for it and dropped after
  (`Hub::ask_by_code`); the hub itself trusts the relay only on the word of
  the invite the code opens. A hub with no relay still leaves its
  addresses: there is nothing else to give.
- **The record is taken back** — written over with nothing, only if it is
  still the one this hub left — once the code is used, out of tries or out
  of time (`Rendezvous::forget`; the last wrong try now spends the code at
  once, not at the next). Not when the hub stops first: those codes lived
  in memory only, and the DHT drops the record within about two hours.
- **The phone publishes nothing**: it looks the library up in the DHT and
  by mDNS, and is neither in the DHT nor announced on the local network
  (`tessera_relay::bind_dialler`). The hub's one-off code endpoint is made
  the same way.
- **A signed release of the app.** The owner's key — RSA 4096, good for
  10,000 days, made on their computer — lives in
  `~/.config/tessera/android-signing/` with a properties file naming it,
  outside the repository; `assembleRelease` signs with it when it is there
  and builds unsigned when it is not (`TESSERA_SIGNING` or
  `-Ptessera.signing` point elsewhere). Losing it means a later release
  cannot update the app already installed: it is the owner's to back up.
  The first release APK is 27 MB (the debug one 38 MB), signed with APK
  Signature Scheme v2, certificate SHA-256 `04c9d223…7322968`. R8 shrank
  it; the core's bindings and JNA are kept whole. On the test tablet it
  installed, started cold in 0.8 s, loaded the core, and pairing with a
  made-up invite for an address nobody has ended in 11 s with the core's
  own error — `Offline`, "Nobody did not answer" — said in the app, as in
  a debug build. Then it was uninstalled.

### 79. What Dependabot found the first time it looked — done

Turned on 2026-12-12 with the repository's GitHub setup; 21 alerts.
- **Updated:** `rustls` 0.23.41 → 0.23.49 (five advisories; it carries
  every iroh connection — sharing, relays, phones) and `cookie` 0.18.1 →
  0.18.4, both within their versions; the desktop's build tools, Vite 5 →
  6.4.6 with esbuild, PostCSS, nanoid and browserslist under it (eleven,
  all in the dev server and build — the app itself is static files the
  daemon serves). `npm audit`: nothing left.
- **Not reachable, and left:** `zip` 8.6.0 (five, one critical) comes only
  with `candle-core` 0.11, the local models' library, which wants `zip` 8;
  every fix is in 9. Candle builds it with no optional features — no
  deflate, AES or legacy decoders — and only reads a PyTorch `.bin` held in
  memory, never extracting anything to disk, which is where the
  file-overwrite and symlink flaws live. `rsa` 0.9.10 (the Marvin timing
  attack, no fix released) comes with C2PA, which Tessera signs with
  Ed25519: RSA only ever checks someone else's signature, with a public
  key, and the attack needs a private one. Both dismissed on GitHub with
  these reasons.
- **rustls 0.23.48 deprecated its *ring* backend** (no post-quantum key
  exchange), which clippy turned into an error. iroh itself runs every
  connection on *ring*, so the relay's TLS stays there with it
  (`tls::crypto`), and moves when iroh does.
- **The phone app is built in CI** (`android.yml`): a debug build and lint
  whenever the app or the four crates its core is made of change.

## Next, from this round

- **The rest of a physical phone.** Not yet seen on real hardware: mDNS on
  real Wi-Fi (the computer's firewall let in only the library's port), the
  camera reading a code off a laptop screen (the tablet's build has no
  working camera), Doze. On the emulator a freshly started app's first large
  send took about 75 s, against 3 s for the same core run on the computer;
  on the tablet the first send took about 24 s.
- **The DHT carries relay URLs only — kept, and the docs corrected.**
  iroh's address lookup publishes relays by default and never IP addresses,
  so "found across the internet by its key in the DHT, dialled directly"
  (sharing.md) held only for a library with a relay. The owner's call
  (2026-12-08): keep it so, and correct the docs — sharing.md, the README,
  the daemon's startup line, the relay and sync crates' docs. A hub without
  a relay is reached at the addresses its peers kept until its network's
  address changes, then by a fresh invite.
- **Post-quantum key exchange**, when iroh moves off *ring* (79).
- **Candle on `zip` 9.** When `candle-core` moves to `zip` 9, take it, and
  the dismissed `zip` alerts go with it (79).
- **iOS**, later, by the same core.
- **Getting a release onto phones.** The release is signed (78) and
  installs by hand (`adb install`, or the APK opened on the phone); nothing
  offers updates yet (F-Droid, or a repository of the owner's own).
- **Videos from phones.** The library takes photos; a phone's videos wait
  for the library to take videos at all.
- **Phase 5, the rest.** Studio composites (inpainting is in; composites
  still need the face layer and their own consent design), generative
  restoration (needs a damage mask), and the enterprise backend — spec §16. A cross-hub graph that shows a peer's
  people (with their owner's agreement, per share) is not built: it would
  send face-layer names across, and wants its own consent design.
- **Semantic search scans every embedding** — 82 ms at 50,000 photos, so about
  a second at half a million. An index when the number says so, not before.
