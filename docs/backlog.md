# Backlog

Issues found by running Tessera against a real library (831 utility-pole
photos from a Samsung phone) and reviewing the interface in a browser, with
later items from further testing. Each item describes what was observed.

Items are ordered by their impact on the owner, not by difficulty.

Completed items are kept and marked **(done)**, together with any related
bugs found while fixing them.

## Interface

### 1. The grid crops portrait photos (done)
`.tile { aspect-ratio: 1 }` with `object-fit: cover` placed portrait phone
photos in square tiles, showing only the middle third. On the field library
this hid the printed overlay with the index number and address, which is
what makes those photos identifiable at a glance.

The grid now uses rows of similar height with each tile at the photo's own
aspect ratio and nothing cropped. Landscape and portrait frames sit side by
side without either being cut.

### 2. Bursts are detected but not used (done)
The library grouped bursts and picked the sharpest frame (`best_in_group`),
and the grid showed a "burst" badge, but every frame still took a tile.

The timeline now shows the best frame with a `+4` badge, and clicking the
badge expands the rest in place. The count comes from the store rather than
the current page, because bursts often span a page boundary and counting the
loaded frames under-reports them. `/api/groups/:id` returns the frames.

**Also found:** `best_in_group` documented "ties go to the earlier frame" but
had no `ORDER BY`, so a burst of equally good frames got an arbitrary best
frame that could change between runs.

### 3. Identified assets are not visible (done)
460 poles were entities in the knowledge graph, available to agents through
`find_entity` and `get_entity`. The interface had no assets section, no asset
view and no way to search them, so the owner could not see what the library
worked hardest to identify.

`/api/entities` and `/api/entities/:id` now expose them to the interface,
most photographed first and respecting vault visibility. An entity whose
photos are all vaulted is not listed. The sidebar has Places and Assets
sections, `/assets` lists all assets with a filter, and `/asset/:id` shows one
asset and its photos.

### 4. No routing (done)
View state existed only in React state. Deep links always opened the
timeline, the back button did nothing, views could not be shared, and only
the first screen could be screenshot-tested.

Every named view now has a URL (`/album/3`, `/event/12`, `/asset/87`,
`/search?q=…`). The photo overlay is a query parameter (`?photo=42`) because
it opens over the current view, so closing it returns to that view instead
of the timeline. Sidebar entries are real links.

**Also found:** the built `index.html` referenced its bundle with a relative
path (`base: './'`), so any deep link requested the bundle from
`/album/static/…` and showed a blank page. The base is now absolute, and the
build output moved to `/static` so it cannot conflict with the app's
`/assets` route.

### 5. Unreadable files are not listed (done)
The header showed a count of unreadable files but no way to see which files
or why, although `DecodeStore::unreadable()` already returned that list with
a reason for each.

`/api/unreadable` serves the list, and the header count links to a view that
shows each file, why it could not be read, and that no action is needed: the
first build with a decoder that supports them will import them.

### 6. Enrichment progress is a single number (done)
"N to enrich" did not show what was running or how fast.

The header now opens a panel with a row per pass, its progress, and an
indicator on the pass the scheduler last reported. The counts were always
available in `/api/enrichment` but were never shown. The notes describe each
pass's cost qualitatively rather than in seconds, since the duration depends
on the installed model.

### 7. Minor interface fixes (done)
- Color swatches are labeled and indicate that clicking runs a search.
- Watched folders show the full path, truncated at the start, so two folders
  named `photos` can be distinguished. (The CSS technique for this moved the
  leading slash to the end of the line, as in `tmp/ui/photos/x.heic/`, until
  the path was wrapped in `<bdi>`.)
- The photo detail view was reviewed for the first time and showed two
  inaccurate things: the stand-in captioner's output ("a solid gray image")
  as a description, and all 29 recognized lines of a field photo, 19 of them
  misread foliage. Mock captions are no longer shown, readable lines come
  first, and fragments are collapsed behind a click.

## Features

### 8. Corrections cannot target assets (done)
A misread index number (213 read as 273) attached a photo to a pole that does
not exist, and the owner could not correct it. Two correction targets now
exist, and both persist through rebuilds:

- `asset-photo:{photo_id}` → `{"assets": ["index 213"]}`: what the photo
  shows, replacing what was read from it.
- `asset:{label}` → `{"label": "index 213"}`: the name of an asset, which
  merges it into an existing asset with that name.

The photo view shows the assets the library associates with a photo, with a
remove button on each and a field to name the correct one. The asset view has
a rename field that follows the asset through merges. Agents can use both
targets through `record_correction`, which now documents them.

### 9. OCR reads the overlay on about half the photos
Measured: an identifier was read on 462 of 831 photos, and was correct 94% of
the time when read. This was investigated and ruled out as a pipeline
problem: the text region is detected but misrecognized, and downscaling,
cropping to the overlay and 2× upscaling all made recognition worse.

**Measured later:** the recognizer returns a confidence of exactly 1.000 for
every line, including junk, so confidence cannot be used to rank or filter.
The interface works around this by showing lines that contain a lower-case
letter or a digit first (real overlay text does, while misread foliage comes
back as runs of capitals) and collapsing the rest. This is a display
workaround, not a fix; improving it requires a better recognizer.

### 10. The appearance pass decodes full-resolution images (done)
Embedding and tagging used the cached thumbnail, but the appearance pass
still decoded the original for every photo, although it works at 128² and
512² internally and the Pass 1 quality step had already measured sharpness
and exposure from the original at import. On 120 real photos the pass took
17.0 seconds; it now takes 0.30.

Each value is measured where it is accurate: a 384 px thumbnail agrees with
the original on media kind, colorfulness (within 0.015) and exposure (within
0.07), but reads sharpness 0.05 to 0.32 *higher*, so focus comes from Pass 1
and the photo's true dimensions come from its record.

### 11. Known gaps carried forward
- **HEIC**: cannot be built or verified on the development machine (no
  libheif headers and no encoder for test fixtures). HEIC files are imported,
  listed under "could not be read" with the reason, and will be processed
  automatically once a decoder is added.
- **Faces**: the detector is still a mock. The spec requires a real one
  before Phase 4 sharing, not earlier.
- **Live Photos**: pairing a still with its motion clip requires video
  import.

### 12. Passes run by a stand-in provider looked complete (done)
A plain build has no OCR or CLIP model, so the stand-in providers processed
every photo, found nothing and marked the work done. Because the real ocrs
reader shipped with the same pass version as the stand-in, installing it later
changed nothing, and the library would have stayed without text indefinitely.

Each pass now records which provider produced its results and redoes the work
when the provider changes, as the decoder layer does for decoders. The daemon
lists every provider at startup, `/api/enrichment` reports them, and the
header shows "N passes without a model", even when nothing is pending, which
is the state such a library ends up in.

### 13. No test beyond 831 photos (done)
The Phase 1 milestone is a 50,000-photo import. A test library built from the
real one was run (see `scale-50k.md`). Four issues were found: the grid
rendered every tile, a timeline page scanned the library twice per burst,
listing entities used one query per photo per entity, and import used one of
twelve cores. All four are fixed and measured. Import went from 4 h 01 m to
49 m, and a timeline page from 509 ms to 3 ms.

### 14. The photo view cannot step through a burst (done)
The view showed "1 of 5 in this burst" whichever frame was open, because it
knew the burst size but not the position. Reaching the other frames required
closing the photo, finding the tile and expanding it.

The frames now appear as a strip below the photo, in capture order, with the
best frame starred and the open frame outlined and scrolled into view. Arrow
keys step through frames, the strip is clickable and Escape closes the view.
Keys are ignored while a text field has focus, where arrows move the cursor.
Each step is a real navigation, so Back steps through the burst too.

**Also found:** the details of the previous frame stayed on screen while the
next frame loaded, and the correction controls remained active, so stepping
quickly could have applied one frame's assets to another. The panel is now
dimmed while stale and accepts no input until it matches the open frame.

### 15. The assets list is flat (done)
460 poles were listed as "index 232 · 1 photo", four hundred times. The
library already knows where and when each asset was last photographed, so
`/api/entities` includes both from the same grouped query, and the view
groups by place or by visit, with most photographed as the third option. If
the grouping field is unknown for a set of assets, the view falls back to the
plain list instead of showing "Place unknown" for everything.

### 16. Corrections cannot be undone from the interface (done)
Corrections persist through every rebuild, which made a wrong correction
permanent: the only option was another correction on top, with both kept on
record.

`DELETE /api/corrections/:id` withdraws a correction and rebuilds. It is an
undo, not a counter-correction: the remaining corrections are reapplied from
scratch, so the library returns to its own reading. Verified end to end: a
photo corrected to "index 213" and the asset renamed to "pole 4471", then both
undone in turn, returned to the ticket number from the file name. This is
owner-only; agents have no tool to withdraw any correction.

### 17. Burst queries ignored vaults (done)
Found while building the strip in item 14, which needed `/api/groups/:id` to
return only frames the owner can open. `photos_in_group` filtered on neither
status nor vault, and `best_in_group` filtered on status only. The frames
endpoint therefore returned a photo whose image the same daemon refused with
a 404, `group_size` counted it (badging a burst of three visible frames
"+3"), and a vaulted frame could become the best frame and represent the
burst in the grid.

### 18. Bursts were grouped during import only (done)
Grouping ran inside a cheap slice, guarded on the embed pass having just
claimed work, which is only true while photos are still arriving. Measured on
a 33-photo import with bursts of 3, 5 and 7: both `bursts_grouped` events
arrived before `scan_complete`, and a frame imported after the last grouping
run was never added to its burst (four frames instead of five) until an
unrelated later photo triggered regrouping.

Grouping is a whole-library operation like the knowledge graph rebuild, so it
now runs at the same points: when the worker becomes idle, and every
`BRAIN_INTERVAL` during long runs. This also removes the cost flagged in the
previous round, where at 50,000 photos the walk ran every 64 photos, and a
daemon restart now regroups a library left partly grouped by an older build.
The trade-off is latency: during a long captioning run, bursts collapse
within `BRAIN_INTERVAL` rather than within seconds.

### 19. Folder scan reported complete before it was recorded (done)
`cargo test --workspace` failed about one run in four on a loaded machine, on
an assertion that a watched folder records when it was scanned. The cause was
in the code: `scan_folder` sent `ScanComplete` and then spawned the write
that records `last_scanned_at`, leaving a window as long as the blocking-pool
queue. Other components wait for `ScanComplete` before querying the scan's
results, and during that window the library reported a folder it had just
scanned as never scanned. The write now happens first.

### 20. Vaults hid images but not metadata (done)
Measured on a running daemon: `/api/timeline` and `/api/search` both listed a
vaulted photo with its path, `/api/photos/:id` returned its full record
(location, EXIF, recognized text, captions), and only the thumbnail and file
returned 404. The grid showed a tile with no image, and anything with access
to the daemon could read the metadata of a photo the owner had hidden. MCP,
the knowledge graph and the summaries handled vaults correctly; the owner's
own HTTP API did not.

`photo.vaulted` was removed. A vault is now a container the owner creates,
names, locks and shares, and the lock alone decides visibility: hidden
everywhere when locked, normal photos when unlocked. Enforcement is a single
predicate applied by every query that lists library contents, since the old
rule was written by hand in nine queries and missing from thirty. Deleting a
vault requires choosing what happens to its photos, with no default. See
[`vaults.md`](vaults.md), including the deliberate differences from the
master spec.

### 21. Place names printed on photos were not read (done)
The reported issue was that the library showed "Cape Girardeau" where the
printed text said "Marble Hill, Bollinger County". Measured first on twenty
real field photos, the situation was both worse and better: for the eight
rural photos the geocoder returned **no place at all**. It only knows cities
of 15,000 or more and will not name a place more than 50 km away, which is
correct behavior but means it has no answer in Gallatin County, while the
photo shows `Shawneetown · Gallatin County · Illinois` in the corner.

The address is read as a *column*, not in reading order. Reading order fails:
on a real frame the line directly above "Gallatin County" was "M", and the
one above that was a bar from the map inset. The stamp is a panel whose lines
share a right edge (each ends within 1% of the frame width of the others,
while map labels are hundreds of pixels away), so the parser anchors on the
line with an unmistakable shape (the coordinate pair) and takes the lines
below it that align with it.

Result: **11 of 20 photos are named from their own overlay**, 7 by the
geocoder and 2 not at all. The six rural photos the geocoder could not name
now have their villages (Shawneetown, Equality, Junction, Ridgway), and four
in the St. Louis area are corrected from "East Saint Louis" to **Sauget**, the
village they were actually in, which was the original report.

Coordinates are never read from the stamp. The recognizer drops decimal
points and reads 3 as 8 (`37.73` came back as `87.73`), so the coordinate line
is only used to locate the stamp. EXIF remains the source of a photo's
location. `location.place_source` records which source named the place, and
the photo view shows "read off the photo" in that case.

**Also found:** `ocr_demo` loaded images with `image::open`, which ignores
EXIF orientation, so the demo read upright phone photos sideways and made the
recognizer look useless. The pass itself was correct.

### 22. Misread town names were stored as places (done)
The previous round estimated 1 in 11 addresses misread. Measured properly, on
every third photo of the field library (983 frames, 188 addresses read), the
rate is about **one in five**, and counties are worse than towns. Counties
pick up map labels on the same line (`Gatewa St. Clair`,
`1 Fementar School St. Clair`) and lose their capitals (`Tayette`, `Payette`,
`Hayette` for Fayette). Towns come back as `JDayton`, `ARA  Sauget`,
`East St. Loiis` and `Nashington Court House`. Grouping readings by county, as
the previous round suggested, would have grouped them by the field most often
wrong.

The survey also showed what makes this fixable: **no misreading ever
repeated.** Each wrong spelling appeared once, alongside several photos of the
same job that agreed with each other. A reading is therefore compared with
others taken nearby (its own grid cell of about 17 km and the eight around
it, in the same state) and is replaced only by a spelling that is clearly the
same name misread (one or two letters off, or with junk prepended), that at
least two nearby photos agree on, and that more photos agree on than on the
original. A reading without neighbors is kept, since one photo in a village
is still the only evidence for that village. On the survey, 37 readings were
corrected and none were made wrong.

The raw reading is now stored separately (`place_reading`, migration 0020,
backfilled from existing data) from the name the photo is filed under.
Correction always starts from the raw reading, never from an earlier
correction, so it can be re-run freely, and a photo whose neighbors are
removed reverts to its own reading. It runs with the other whole-library
operations, before the knowledge graph is rebuilt. Vaulted photos neither
vote nor are corrected.

**Also found: the parser caused some of the errors.** `St. Clair-County`,
`St. ClairCounty` and `Madison Count` were not recognized as counties, so the
line was taken as the *town* ("St. Clair-County, Illinois"). Re-read, those
frames now give O'Fallon, Bethalto and Sauget. In addition, `fold()` converts
`v` to `y`, but street words were compared unfolded, so `avenue`, `drive`,
`lane` and `place` never matched and the end of an address (`AvenLe`) was
filed as a town. That frame now names no place, which is correct.

**Still wrong, and not fixable this way:** a reading with no neighbors to
outvote it (`Kirkwooc`, one photo), a reading too garbled to match (`DaVior`
for Dayton), and a town split across two lines (`Washington Court` / `House`,
filed as `House`).

### 23. Undoing a face name restored the wrong name (done)
Reported as "undoing a first name leaves the label", which was true: the store
had no way to make a cluster unnamed again. Investigating found a worse
issue. Undo restored the undone correction's `before` value, which is only
correct when the undone correction is the latest. After naming a cluster Al,
then Bo, then Cy, undoing Bo set the name to **Al** over Cy, who was still on
record. Undo now sets the label to the last name still on record for that
cluster (applying the same logic as other corrections), and
`FaceStore::unname_person` clears it when none is left. The target is matched
exactly, since `person:1` is a prefix of `person:12`.

### 24. Agents could not be granted vault access (done)
Spec §9.1 says vaulted photos are hidden from local agents by default *with a
per-agent override*, but only the default was built. The owner can now grant
one agent access to one vault from that agent's page. It is a grant like a
tool grant (`vault:{id}` in the same table, audited the same way and cleared
by "Reset to defaults"), and it applies only while the vault is unlocked: the
grant controls who may look, the lock controls whether anyone can.

The ten places where MCP tools filtered vaulted photos independently were
replaced by one `Sight` value, computed once per call from the agent's grants
and the currently unlocked vaults. Only read tools use it. Tagging, changing
sensitivity, editing and displaying vaulted photos remain unavailable to every
agent, since permission to view is not permission to act, and the knowledge
graph and context resources never contain vaulted photos.

**Also found:** a deleted vault's id can be reused. A leftover grant would have
applied to the next vault with that id, so deleting a vault now deletes every
grant to it in the same transaction. Grants do not follow photos moved to
another vault, since the owner granted access to a vault, not to its contents.

### 25. Shares required the owner's computer to be on (done)
Two hubs could share an album only while both were running. When the owner's
laptop was closed, peers could see and add nothing. Spec §9.3 calls for
encrypted collections synced through a relay queue.

A relay (`tessera-relay`, `tessera relay` in the bundle) now stores each share
sealed to its peer, each photo once under the album's collection key, and an
inbox for contributions. Peers collect into a local mirror, and the Sharing
screen shows when a response came from it. Measured on loopback with real
12 MP field photos: an album of three published in 1.8 s (six sealed
renditions, 6.4 MB). With the owner stopped, the peer listed it with places,
opened previews instantly and originals in under a second (each identical to
the owner's file), and added two photos that the owner imported when it came
back. A revocation reached the relay within seconds, after which the relay
held nothing. See `docs/sharing.md`.

**Also found:** the inbox was processed after the album's photos were
published, so a contribution reached other peers only one publish cycle
later; it is now processed first. Connecting to an offline hub also waited
for QUIC's own timeout of 30 seconds per request, so a grid of previews would
have taken minutes before falling back. A six-second connection timeout and a
30-second memory of unresponsive hubs made the first request take six seconds
and the rest return immediately.

### 26. Shares were limited to one whole album (done)
Spec §9.2 grants a *scope*: albums, places, date ranges, tags and folders,
minus exclusions. A share was one album, so "Missouri, except photos tagged
private" required maintaining an album by hand, and a narrower share of an
album was impossible.

A share now holds a scope: included selections (every condition in a
selection must match) minus excluded selections, evaluated on the owner's hub
on every request, so photos that start to match join the share and photos
that stop matching leave it. The peer sees only the share's name, never the
scope, since exclusions would reveal what is withheld. Only the owner's own
tags can include a photo; a detector's guess cannot widen a share. The
Sharing screen builds a scope row by row and shows how many photos it would
share before granting. Tested with two real daemons on twelve pole photos:
"Missouri, except #private" previewed 7 of the 8 Missouri photos, the peer saw
a share named "Missouri" with those 7 and their places, and a contributing
share without an album was refused with an explanation. See "Scope" in
`docs/sharing.md`.

**Also found:** relay collections were keyed by album. With scopes, two shares
of one album can contain different photos, and keys given to the narrower one
would have opened the wider one's photos on the relay. A collection is now
keyed by scope. Migration 0023 re-files existing data under the album's scope
key, so nothing is sent again. The share table had to be rebuilt to drop its
required album column, and SQLite's deferred foreign key checks do not survive
renaming a table into place: violations counted when the old table is dropped
are never cleared. The migration therefore renames the old table first and
rebuilds `contribution` to reference the new one. Finally, checking whether
one photo was in a scope took 10 ms at 50,000 photos, because
`IN (subquery)` built the entire album or tag set for each check, and every
photo fetch performs one. Correlated `EXISTS` lookups with the photo pushed
into each selection reduced this to 30 µs.

### 27. Vault sharing was recorded but not implemented (done)
The Vaults screen accepted a peer's name in a text field and stored it, but
nothing was ever sent. A vault is now shared like anything else, with a share
whose scope names it. Only that share includes the vault's photos, only while
the vault is unlocked (the same lock that applies to the owner and to
agents), and only over live connections, never through a relay, which is read
while the owner is offline and the vault is locked again. Tested with two
real daemons: a place share that included a St. Louis photo stopped including
it as soon as the photo was moved into a vault (7 to 6), locked or not; the
peer saw "Paperwork" with 0 photos while it was locked and 2 when unlocked,
and got "no such photo" for one of them as soon as it was locked again. The
owner's count shows "0 photos · 🔒 2 more while unlocked", so a locked vault
is not shown as empty.

**Also found:** SQLite reuses a deleted vault's id for the next vault, so a
share naming vault 3 would have included whatever vault became number 3 next.
Deleting a vault now revokes every share of it. The old free-text records were
removed rather than converted, since a typed name is not a grant. One issue
during testing was specific to loopback (a restarted hub gets a new port and
loopback has no discovery) and is documented in `docs/sharing.md`.

### 28. Peer agents could not query shares (done)
Spec §9.3 describes agent passthrough (your agent → your hub → her hub → her
policy → a filtered answer), and §8.7 an owner setting to control it. A
peer's people could browse a share, but their agents had no access and the
owner had no setting for it.

Each share now has an **agents** setting, off unless the owner enables it and
changeable at any time. A peer's agent calls `list_peer_shares` and
`search_peer_share` on its own hub, which queries the owner's hub live. The
owner's policy answers from exactly what the share's memory setting already
allows, refuses with an explanation when a query needs more, and records each
query and its result under the peer. The peer tools are also off by default on
the requesting side, in their own group on the Agents screen. Tested with two
real daemons on the pole photos: with agents disabled on the Missouri share,
the peer's agent saw it counted under `closed_to_agents` and received the
owner's refusal; once enabled, it found six photos, one in Ferguson and two on
26 June; once disabled again, it was refused again, and the owner's audit
showed `in Ferguson: 1 of 1 photos`.

**Also found:** the audit log first recorded a one-day query as
"2026-06-26–2026-06-27", because the date range exchanged between hubs ends at
the following midnight. It now shows the last day queried, or "on 2026-06-26"
for a single day.

### 29. Counting a large share took most of a second (done)
The Sharing screen counts every live share, and the owner's count for a share
that names a vault runs the scope twice: once as is and once as if the vault
were unlocked. Measured at 50,000 photos (`tessera-share/tests/perf.rs`,
release build): 0.46 s for the peer's view and 0.85 s for the owner's, per
share. The scope query selected ids and then loaded each photo separately. It
now returns full rows in one query and computes the locked count in the same
pass: 0.10 s and 0.11 s.

Also measured and kept as is: a live contribution responds only after import,
0.38 to 0.44 s for a 2.5 MB field photo between two release daemons, including
transfer. Responding before import would save a fraction of that and leave the
sender unsure whether it arrived.

### 30. The peer audit log was hard to read (done)
Opening a shared album fetches every preview, and each fetch is a separate log
entry, as it should be. On screen, a series of fetches through one share is
now shown as one line summarizing what was sent (tested with two real
daemons: `fetch ×7 · 6 previews, 1 original · 2.2 MB`) and expands to the
individual requests. Any other repeated request with the same answer is shown
as one line with a count. On the end-to-end test library this reduced the
owner's view from 44 lines to 26.

**Also found:** most of the remaining lines were twenty "pair: already paired"
entries, each a failed attempt to reach a hub restarted on loopback. A new
invite from an already paired hub was refused before its address was read, so
it could not update anything, and connections were not retried for 30
seconds after a failure. Redeeming such an invite now updates the address on
both sides (the transport has just confirmed where that key is) and clears the
failed-connection cooldown: from a 502 to a successful answer in 0.04 s.

### 31. On this day (done)
Spec §10.4 describes rediscovery features. The first is **On this day**:
photos taken on today's date in earlier years, one row per year, best first,
one frame per burst. It excludes what Highlights excludes (screenshots,
documents, vaulted photos) and anything marked sensitive, since an unrequested
memory should not be a passport scan. Photos the appearance pass has not
processed yet are included, so it works from the first scan. "Today" is the
viewer's date, sent by the interface, and the date matched is the camera's
own date, since capture times use its local clock. It appears at the top of
Highlights, is hidden when there are no matches, and is available to agents as
`get_on_this_day` (granted by default, like other read tools). Tested on the
pole photos with the browser clock set to 1 July 2027: "A year ago — 2026",
all ten from that morning. 14 ms at 50,000 photos, or 59 ms if every photo
was taken on the requested date.

**Also found:** the 50k smoke test had been failing, with page 51 of the
timeline taking 49 ms, longer than reading the whole library. Since vaults
were added (migration 0018), every view includes `vault_id IS NULL`, and
SQLite used the vault index for it, which narrows nothing since nearly every
photo is in no vault, and then sorted all 50,000 rows to return one page
instead of using the timeline index. The condition now tells the planner not
to use that index, and page 51 takes 0.23 ms. Under the old plan, the cost
grew with every photo added. In addition, Highlights showed "No photos here
yet — watch a folder to begin" below a row of photos while the appearance pass
had not run. It now says the best photos will appear once each photo has been
analyzed.

### 32. Spaces: shared galleries (done)
Spec §9.4 describes spaces. Following the owner's decision, the creator of a
space owns it and shares it member by member with one of three permissions:
view (a *share*), add, or add and remove (both *collaborations*). A space is
one of the owner's albums plus a share of it per member, so everything shares
already support (scope, vaults, settings, relay, audit and revocation)
applies. New are the `curate` role, the `Remove` request, membership
(migration 0026), and removing photos from an album at all, which was not
possible before. Removal takes a photo out of the space, never out of anyone's
library. A member is shown which photos they added, but not who added the
rest. Tested with two daemons in the browser: the owner created "Reunion 2026"
and added the peer as an add-only collaborator; the peer added two photos
("added by you") and had no Remove option; after being promoted to add and
remove, the peer removed one of the owner's photos (`took f1c03512c6f7 out` in
the owner's audit, 6 to 5 for everyone); closing the space left the peer with
nothing and the owner's album with all five.

### 33. Spaces: removing own photos, member names, offline removal (done)
The owner's decisions after #32: an add-only collaborator may remove photos
they added (anything else returns `you can only take out photos you added`);
members see each other by hub name and role, and see who added each photo;
and a removal requested while the owner is offline is placed in the owner's
relay inbox and decided, under the rules at that time, when the owner is back.
Tested with two daemons and a loopback relay: the peer saw "added by Office"
under the owner's photos and Remove only under its own two; removed one live;
with the owner stopped, removed the other from the relay copy ("comes out
when Office is back"); after restarting, the owner's audit recorded
`via the relay: took c0168170643e out` and the space went from 4 to 3 photos.

Follow-up, reported by the owner: the "coming out" label existed only in the
open page, so a reload lost it. The member's hub now keeps a record of each
removal it requested (migration 0027, `Hub::settle_removals`), resolved the
next time it checks: a photo that is gone is done, and a photo still present is
requested again live. A refusal is shown until the member has seen it. Tested
in the browser: removed with the owner stopped, page reloaded, label still
shown; owner restarted, label and photo gone.

### 34. Space stories (done)
Spec §10.5 describes stories, which need nothing new from the library: a
space's photos from all members, presented as an event (chapters split at
pauses, with moments captured by several people marked as multiple angles),
as progress (Day 1, Day 8 and so on, with new places), or as a year (twelve
photos per month). One generator serves both owner and member, so a member's
story contains only what their share shows, and a story can be saved as one
self-contained web page. Tested in the browser: the owner's "Picnic" as an
event ("4 photos from 2 people, 9:19 – 10:13 AM"), the peer's as progress,
and the peer's page saved (184 KB with four embedded images, opens from
disk).

### 35. Forgotten gems (done)
The second rediscovery feature from §10.4. **Forgotten gems** are good photos
(the library's top quarter by appearance score) taken more than a year before
the viewer's current date and never opened in Tessera. Photos from a trip or
gathering (+0.15) or whose real caption mentions people (+0.10) rank higher.
Work photos (inside a job event) and sensitive photos are excluded, with one
frame per burst and at most two per day. Tracking which photos were opened is
new: migration 0028 stores a row per photo the owner opened
(`POST /api/photos/:id/viewed`, sent by the photo viewer); agent reads do not
count. `GET /api/forgotten-gems?date=` serves the Highlights screen, below On
this day, and `get_forgotten_gems` serves agents, granted by default like
other read tools. Tracking starts when the feature is installed, so initially
every old photo counts as unopened; the score threshold and per-day limit
keep this from flooding the row. Tested in the browser with a backdated copy
of a real 14-photo library: one gem (2024), opened, gone after reload.
"Emotionally rich" is inferred from events and caption words, not faces,
since the face detector was still a stand-in.

### 36. Stories spread photos evenly instead of choosing the best (done)
A year story showed twelve photos per month, spread evenly, because a member's
hub had no quality scores for the owner's photos. A share now includes each
photo's aesthetic score (`RemotePhoto.score`, two decimals) when its memory
setting is facts or higher, as a fact about the photo like its place, and each
month shows its best twelve: best first, one per moment and two per day while
others remain, with each limit relaxed only when nothing remaining satisfies
it. One great afternoon contributes its best frame, and ordinary days still
appear. A chapter with more than one photo uses its best as its cover
(`Chapter.cover`), shown larger on screen and in the saved page. Stories
without scores behave as before. Tested with two hubs: owner and member chose
the same cover, from the library's scores and from the share's.

### 37. Circles view of people over time (done)
Spec §10.3, "the circles". The face layer knew each person's photos, but
nothing compared them. `FaceStore::circles(limit, min_photos)` counts each
person's photos and each pair's shared photos per capture year (two grouped
queries over active photos outside locked vaults; undated photos count toward
totals but no year), and `photos_together(a, b)` returns the photos behind a
connection. Routes: `GET /api/circles` (by default 40 people with at least 2
photos) and `GET /api/people/:a/with/:b`. The Circles view (`/circles`, linked
under People) lays people out once using all years, with a small deterministic
force layout in which connections under 8% of the strongest are drawn but
exert no force, so groups separate instead of collapsing into one cluster.
The year scrubber changes sizes and lines but never positions: each year is
drawn on one scale, people absent that year are shown as faint dots, and a
play button steps through the years. Clicking a circle opens the person, and
clicking a line or a "most often together" row opens `/together/a/b`. It is
owner-only: face data is never shared or available to agents, and there is no
MCP tool for it. Tested on a generated library of 474 photos from 2016 to
2025: family, colleagues (from 2019) and old friends separated into their own
areas, and the scrubber showed the colleagues appear and a grandparent fade.
Not built: federated circles across hubs (Phase 5). The real face detector
arrived in #39.

### 38. The You dashboard (done)
Spec §10.6, the "you" dashboard. `InsightStore::you_stats(top)` (new module
`tessera-core::insight`) computes in one call, over active photos outside
locked vaults: totals and the range of years; photos per month; the most
revisited places, ranked by distinct days rather than photos so that three
visits outrank one busy afternoon, with each place's years and mean position;
countries; cameras and phones from EXIF `Make` and `Model`, with the reader's
quotes removed and duplicates merged ("Apple iPhone 13" rather than
`"Apple" "iPhone 13"`, "NIKON D750" rather than "NIKON CORPORATION NIKON
D750"), with first and last use; and a quarter-degree travel grid.
`GET /api/you` adds the eight most photographed people from the face layer.
The screen (`/you`, in the sidebar under Highlights) shows four stat tiles, a
bar per month with a hover readout, places and people as aligned bar rows
linking to a search and to the person, device history as spans across the
years, and the travel grid on plain latitude and longitude fitted to the data.
There is no base map, because map tiles would come from a server that would
then learn where the owner has been. Place labels on the grid are placed
greedily and skipped where they would overlap. 232 ms at 50,000 photos with
places and EXIF (release build, `perf_tests::you_dashboard_at_50k`). Tested on
a generated library of 2,005 photos over ten years.

### 39. Real face detection, with consent (done)
The face pass only had `MockFaceDetector`, and the daemon never attached it,
so People, the circles and the dashboard's people section were empty on a
real library. `tessera-ai::YunetSfaceDetector` (feature `faces`) now uses
YuNet 2023mar for detection (MIT) and SFace 2021dec for embeddings
(Apache-2.0), chosen over InsightFace, whose weights are non-commercial, as
ONNX models on rten, CPU only. The files (39 MB) are downloaded from the
OpenCV model zoo on first use and rejected unless they match pinned SHA-256
hashes. `TESSERA_MODEL_DIR` can point to a folder that already contains them.
SFace is an old export, and `onnx_patch::modernize` fixes three things rten
cannot run, without a protobuf dependency: `Dropout`'s `ratio` attribute, 174
weights listed as graph inputs, and node names equal to the values they
produce. Photos are letterboxed into YuNet's 640² input, faces under 36 px are
skipped, and each face is aligned to the ArcFace five-point template with a
least-squares similarity transform before embedding. On public-domain White
House photos: 60 ms per photo plus about 20 ms per face (release build), one
man at 0.69 to 0.83 similarity to himself across six photos, and relatives at
most 0.43 to each other. The same-person threshold
(`FaceDetector::same_person`, new) is therefore 0.45: an angled shot may start
a second cluster, but a daughter is never filed as her mother. On those ten
photos: 19 faces, 14 clusters, no false merges.

**Consent.** Faces ran only after the owner accepted `docs/faces-consent.md`
in the app (`/faces`). The recorded version is a hash of the text, so changing
any word turned faces off until the text was accepted again. Endpoints:
`GET /api/faces`, `POST /api/faces/consent {version}` (an outdated version is
refused, and the models load before consent is recorded, so a failed download
records nothing) and `DELETE /api/faces`, which detaches the detector, waits
for any batch in progress (`AppState::face_pass`), then deletes in one
transaction every face, scan, name, name correction, the consent and the
provider record (`FaceStore::forget_faces`). The daemon holds a `FaceLoader`
and resumes faces at startup when consent is current. The wording was a draft
awaiting the owner's approval and was marked as such on screen. *(Superseded
by #61: faces are on by default, and consent is asked only for sharing
people.)*

**Also found:** re-detection (a new face provider or a decoder change)
renumbers clusters, and names were stored by cluster number, so they would
have been assigned to the wrong people. Both cases now clear names along with
the faces. Carrying names across re-detection by photo overlap was not built
at this point (see #42).

### 40. Peer agents could find photos but not view them (done)
Owner's decision: an agent may view a peer's photo **when the share allows
agents and includes images**, the two settings the owner already controls,
with nothing new to configure. On the wire, `Request::Look {share, photo}`
("look" in the audit log); the `look` policy refuses with `AGENTS_NOT_ALLOWED`
or `NO_PICTURES_FOR_AGENTS`, otherwise handles it as a person's fetch at
preview size (with scope, vaults and sensitivity applied as usual), and
records `an agent looked at <hash>`. Only previews are returned, even when the
share includes originals, and only over live connections, never from the
relay. `Hub::remote_look` handles the requesting side, and MCP
`view_peer_photo {peer, share, photo}` (peer group, off until granted) returns
the preview as MCP **image** content, the first tool to do so: a result may
contain `$image {mimeType, data}`, which `protocol` sends as an image item
next to the text. SKILL.md now documents the peer tools. The Sharing screen's
setting reads "their agents may search and look". Tested hub to hub
(`tests/agents.rs`) and daemon to daemon over MCP (`share_api_tests`).

### 41. People in share scopes (done)
Spec §9.2 allows people in a scope, and the owner requested it after #39.
`Selection` gains `person` (a key) and `unconfirmed`. The store evaluates it,
and it is the only condition that reads the face layer. **Including** a
person selects photos with a *confirmed* face of that person
(`face.confirmed`, migration 0029), or any match when the owner chose
`unconfirmed`. **Excluding** a person removes every match, every photo without
a `face_scan`, and everything if the key no longer exists. People are
referenced by `person_key` (random, per cluster, kept through renames, moved
on merge and deleted with the faces), so a share can never point at someone
else after re-detection reuses cluster numbers.
`ShareStore::scope_person` is the only other face-layer read in the sharing
path: a name for the owner's screen and for the default share name. Grants
refuse an unknown or unnamed person.

Owner side: `FaceStore::{person_named, merge_people, unmerge_people,
person_faces, get_face, confirm_faces, unconfirm_faces, move_face,
named_people}`; routes `GET /api/people/:id/faces`,
`POST /api/people/:id/confirm`, `POST /api/faces/:face/not-them`,
`GET /api/faces/:face/crop` (the face cropped from the original through the
decoder the pass used) and `GET /api/share/people`. Naming returns
`same_name` and waits for `merge: true|false`. The `faces:`, `face:` and
merging `person:` corrections are undone by restoring faces and keys. Share
preview and overview include `people {people, waiting, held_back}`,
`GET /api/faces` counts person shares, and the Faces screen shows a warning.
Interface: a "person" condition in the share form (named people, "n of m
confirmed", "also send photos I haven't confirmed"), face review on the
person page (with crops shown before naming, so the intended face in a group
is clear), the merge question, and warnings on shares that name a person who
no longer exists. The consent text now lists sharing as a purpose, which as a
new version asks again.

Tested: the store (`share_scope_tests`, 5 new tests), hub to hub with the wire
traffic inspected for keys, boxes, clusters and faces at full content and rich
memory (`tessera-share/tests/people.rs`), the daemon (`api_tests`), and two
release daemons with real faces on the White House photos: naming,
confirmation in the interface, merging two Biden clusters in the interface, a
share of Barack Obama built in the form (4 confirmed photos sent, the fifth
withheld), "the library except Michelle" (8 of 10, her unconfirmed matches
withheld), faces turned off (both shares to 0, with a warning on the Sharing
screen), and faces turned on again with Obama renamed and confirmed (both
shares stay at 0).

**Also found:** the person-scope SQL as a correlated `EXISTS` took 23 s at
50,000 photos; it now uses set membership, 6 ms and 85 ms. The photo grid also
marked every photo in a person, event, album, "together" or agent result list
as "could not be read": those lists contain only ids, and the grid treated a
missing size as an unreadable file. It now waits for a size the library has
*recorded* as missing.

### 42. Re-detection lost all people data (done)
Requested by the owner after #41. A new face detector or decoder detected
every face again and cleared names, confirmations and keys, so every
person-based share stopped working. The owner's work is now carried over to
faces found in the same positions (`tessera-store/src/carry.rs`). A face the
owner *worked on* (in a cluster with a name or key, confirmed, or removed from
someone with "not them") keeps its row (so its corrections can still be
undone), its cluster and its confirmation. The others were the detector's
guesses and are discarded.

On re-detection, every template is cleared at once (`face.embedding` set to
zero length, marking an *earlier* face) and every scan is marked stale rather
than deleted (`pass_version = 0`), so shares contain exactly what they did
while re-detection runs: a waiting face still counts as before, and a photo's
earlier scan still applies to exclusions until the new detector has processed
it. Re-scanning a photo (`put_faces_in`, which now receives the frame size it
processed; migration 0030 records it on `face_scan`) pairs each earlier face
with the new face that overlaps it most (boxes as fractions of each scan's
frame, IoU of at least 0.3 with one centered inside the other, one to one),
and the pair takes the new box and template. An earlier face that is not found
again keeps its earlier status, with its box mapped into the new frame when the
frame is the same image at a different size, and is shown on its person's page
as *earlier detector* for the owner to keep or remove. The Faces screen counts
faces awaiting re-detection and faces not found (`FaceStore::earlier_faces`).

Photos with earlier faces are scanned first, so named people get their new
templates before faces only the new detector sees are clustered. New clusters
are numbered above every number held by a face, name or key
(`FaceStore::max_cluster_id`), both in the pass and in "not them", so a new
cluster never takes the number of someone whose faces have not been
re-detected yet. (This was already a bug: a named person whose photos were all
removed lost their number and their name to the next new cluster.) The one
exception is replacing a stand-in detector with a real one, which starts from
scratch, since a stand-in's boxes are not real faces. The same rule applies to
a new pass version of the same detector, photo by photo.

Tested: `carry` unit tests (pairing across box conventions, neighboring faces,
frames of a different size and shape), the store (`carry_tests.rs`, 7 tests:
new detector, new decoder, a face found where someone else was, undo after
re-detection, stand-in, same detector, reserved numbers), the pass end to end
with the mock (`face_pass_tests`), 50,000 photos
(`perf_tests::redetection_at_50k`: reset in 84 ms, next batch 35 ms, 0.07 ms
per photo), and two release daemons with real faces on the White House photos:
Obama (4 confirmed, one "not him"), Michelle (1 of 2 confirmed), Biden named,
and three shares to Grandma. The Office hub's decoder record was then set back
one version and the daemon restarted. YuNet and SFace found every face again;
names, keys, the four confirmations and "not him" carried over by row; the
eleven unnamed faces were reclustered under numbers above 15; Grandma's three
shares contained the same photos by hash; and undoing the "not him" and a
confirmation made before re-detection worked afterwards.

### 43. Person spaces (done)
Spec §9.4 and §10.5 mention childhood reels and anniversary retrospectives;
this builds on #41. A space can now be created *of* a person the owner named
(`POST /api/share/spaces {…, person: key}`; `policy::open_space` takes the key
and refuses an unknown or unnamed person, as grants do). Its gallery is
`Space::scope()`: the album plus every photo the owner confirmed shows the
person, following the rules of a person share. A photo confirmed later
appears for every member at once, no face data is sent, and the key survives
renames and re-detection (#42) and is lost when faces are turned off, after
which the space contains only its album.

A photo included because it shows the person is in no album, so removing it
(a curator's `Remove`, or the owner's new
`DELETE /api/share/spaces/:id/photos/:photo`) goes through
`policy::take_out_of_space`, which records it in `space_taken_out` (migration
0031) and so removes it for every member. Members' scopes exclude
`Selection::taken_out_of`, a condition only a space's own shares may use (a
grant refuses it, and a scope refuses it as an inclusion). Adding the photo to
the space's album again, by the owner or through a member's contribution,
restores it. A contributor can still only remove their own additions.
Album-only spaces' scopes, and therefore their relay collections, are
unchanged. The owner's card lists what members see
(`GET /api/share/spaces/:id/photos`, not the album), shows who the space is of
and how many of their photos await confirmation, and the owner's space story
uses the same scope. The new-space form offers "of <person> (n of m photos
confirmed)" and names the space after the person.

Tested: hub to hub (`tests/spaces.rs`: only confirmed photos, a member's
addition alongside them, confirmation later, a contributor refused and a
curator allowed to remove a photo in no album, restoration through the album,
no key data on the wire, faces turned off), the API (`share_api_tests`: card,
photos, removal by the owner, a grant with `taken_out_of` refused), and two
release daemons with real faces: a space "of Barack Obama" created in the
interface, Grandma added as a collaborator, her hub listing the same four
photos as his share, and one photo removed on the owner's card and gone from
hers.

### 44. Photos embedded in screenshots (done)
Spec §10.4, "rescued from screenshots". A photo sent in a chat, a video call
frame or a social media post often exists only as a screenshot, filed among
receipts and conversations and never treated as a photo. The appearance pass
(version 3) now looks for a photo inside every screenshot
(`tessera-ai::rescue`, no model).

A pixel is *busy* if it differs at all from its right or lower neighbor.
Interface fills are exact, both in lossless screenshots and in the flat blocks
of lossy ones, while even a studio portrait's backdrop varies slightly. The
photo is the largest rectangle that is almost entirely busy (at least 72%),
found from rows that are busy across the screen, refined by columns and rows,
with edge lines removed while they are less busy than a photo (compression
ringing, or a line of text running up to it), and extended across partly flat
lines (a window blown out to white is as flat as interface chrome, but the
curtain beyond it is not) up to a fully flat line or the frame edge. It must
be the size of a photo (at least 30% of the width, 10% of the height and 8% of
the screen), must not be crossed by a flat line (a grid of thumbnails is not
one photo), and must have varied tones: its four most common colors cover at
most 40% of it, and it has at least 48 gray levels, so black-and-white prints
qualify, which a color count would reject. Measured on real phone
screenshots: photos score 0.03 to 0.08 with 254 to 256 levels, and text 0.57
and above. Detection runs on the original, not the thumbnail, whose fills are
no longer exact, and is stored as `appearance.photo_within` (migration 0032).
The photo is cropped at full size with each edge moved to the boundary between
chrome and photo (`rescue::place`): exact for lossless images, within one
compression block for JPEG.

`RescueStore` (new) lists candidates (screenshots containing a photo, active,
outside every vault and not yet decided, newest first) and records the owner's
decision (`rescue`). Routes: `GET /api/rescued`,
`GET /api/rescued/:id/preview` (**the photo only, never the surrounding
conversation**, which is often why the screenshot was marked sensitive),
`POST /api/rescued/:id` ("Keep it": cropped, written to the library's
`rescued/` folder, imported as a photo dated when the screenshot was taken and
linked to it) and `DELETE` ("Not a photo"). Both are `rescue:` corrections.
Undoing a keep moves the kept photo to the trash and offers the screenshot
again. Highlights shows candidates next to "On this day" and "Forgotten
gems".

Tested: `rescue` unit tests (a chat photo cropped exactly, a text-only
conversation, a photo viewer with black bars, a blown-out window, a
black-and-white print, a thumbnail grid, an avatar, and a JPEG screenshot
within one block), the API (`rescue_tests`: offered, preview with the photo's
dimensions, kept at exactly the photo's size and date, kept only once,
declined, and both undone), and real phone-sized screenshots rendered by
headless Chrome at 1170 × 2532 from five pages (a chat with the Obamas' Green
Room portrait, a text-only chat, a feed post with Biden's portrait on a smooth
studio backdrop, a photo viewer showing the Oval Office, and an article with
a byline avatar), plus a JPEG of the chat. The four with a photo were offered
and cropped within 3 px of where Chrome drew them, the text chat and the
article were not offered, and "Keep it" in the app produced a 708 × 472 photo.

### 45. Proactive album suggestions (done)
Spec §10.4 describes proactive surfacing ("9 photos of you and your
grandfather you haven't opened since 2019 — album?") under §6's rules for
proposals: precision over novelty, one tap to accept or decline, both recorded
as corrections. `tessera-core::suggest` is pure logic over the stores, so the
MCP server without AI can use it too. It produces three kinds of suggestion:

- **faded**: a named person not photographed for two years, with eight or
  more photos, none opened in Tessera;
- **together**: two named people not photographed *together* for two years,
  with six or more such photos. (A couple photographed every week is ongoing,
  not faded, and was the first thing suggested before this rule.)
- **occasion**: a trip, gathering or milestone (never work), with eight or
  more photos, nine in ten never opened.

Only photos taken over a year ago, active, outside every vault and not
sensitive are considered, and a set already half in albums counts as
gathered. Faded people come first, then faded connections, then occasions,
longest forgotten first. `SuggestStore` (new) reads what the face layer and
knowledge graph do not: unopened photos, photos in a time range, which photos
are in albums, and deletion of an album created by a suggestion once nothing
else uses it.

An answer is a correction `suggestion:{key}`, keyed by the set (people by
sharing key, occasions by start time), so a declined suggestion is never
offered again, and an accepted one creates a manual album named after it.
Undoing an acceptance removes its photos and deletes the album unless
something else was added to it or uses it. Owner: `GET /api/suggestions`
(three at a time), `POST /api/suggestions/answer {key, yes}` and the "Worth
gathering" card at the top of Highlights. Agents: `get_suggestions` (a read
tool, granted by default; suggestions based on the face layer are only given
to agents granted the face tools) and `answer_suggestion` (a write tool, off
until granted and attributed to the agent). SKILL.md explains how to present
suggestions: one at a time, in the agent's own words, acting only on the
owner's acceptance.

**Also found:** an occasion's photo range query took 3 ms each at 50,000
photos because the planner used the status index. `+status` keeps it on the
capture-time index, reducing all suggestions from 0.75 s to 164 ms
(`perf_tests::suggestions_at_50k`).

Tested: the store (`suggest_tests`: what is offered and in what order, an
active connection and a person photographed this year not offered, opened,
sensitive and already gathered photos, accept, decline and undo, and an album
modified after acceptance kept on undo), the API (`suggestion_tests`), MCP
(`mcp_tests`: people withheld until granted, and answers denied until granted
and then attributed), and a release daemon on the generated ten-year library:
the three people who fade from it were offered, "Make the album" created it,
and over MCP an agent received nothing about people until granted, then the
faded connection "Dana & Grandpa Lou".

### 46. Face consent text audited against the code (done)
The face consent text (`docs/faces-consent.md`) was checked against every path
face data takes: tables, corrections, the agent audit log, the browser, the
sharing protocol, agent tools and resources, and the database file. Each gap
was closed and covered by a test:

- **"Permanently deletes" did not.** Deleted rows remain in a SQLite file's
  free space and write-ahead log, so a template deleted at withdrawal, or at
  an earlier re-scan, could be recovered from disk. Withdrawal now deletes with
  `secure_delete`, then runs `VACUUM` and truncates the log. If another
  program holds the file, the rewrite is recorded and completed at the next
  open (`withdrawal_tests` searches every byte on disk for the template, name
  and box, and fails if the rewrite is removed). Verified on a release daemon
  with the real detector: 19 templates deleted from the paused screen, a
  0-byte log, and neither a template nor the name anywhere in the files.
- **Names survived withdrawal** in suggestion answers (their titles) and in
  the agent audit log (`label_cluster` arguments). Both are now removed;
  audited calls remain on record with their arguments redacted.
- **A web page could read the People screen through DNS rebinding.** A
  same-origin `GET` carries no `Origin` header, so only `Host` indicates the
  destination. It must now be a loopback address
  (`mcp::is_local_authority`).
- **Browsers cached face crops and names on disk.** Every JSON response and
  face crop now sends `Cache-Control: no-store`.
- **An agent could create a correction that the owner's undo would apply**,
  for example a `face:` correction with a `before` value that assigns a face
  to a person, and through that to a share. `person:`, `face:`, `faces:`,
  `suggestion:` and `rescue:` corrections can now only be written by the routes
  that create them (`tessera_core::OWNER_ONLY_CORRECTIONS`).
- **Excluding a person briefly let a photo through**, between the pass storing
  a batch's faces and clustering them (see `docs/sharing.md`).
- **The default name of a person share was the owner's name for that person**,
  which the peer sees. There is no default now; the owner must enter one.
- **Agents could learn about people without the face tools**, by opening a
  person's page on the owner's screen (`navigate_to person:N` confirmed the
  person existed) and by opening an album created from a people suggestion and
  named after them. Both now require the face grant, and every face tool,
  resource and people suggestion also requires faces to be enabled.
- **Outdated consent still served everything and could not be withdrawn.**
  When the wording changed, the Faces screen said "none is kept" while
  thousands of templates were stored, and offered no way to delete them, nor
  in a build without the detector. Faces are now **paused** in that state:
  nothing is scanned, and nothing new about people reaches agents,
  suggestions or shares. The screen shows what is stored and always offers to
  delete it.
- **The database was readable by other users** under a permissive umask (0664
  on the development machine). It is now created owner-only, and permissions
  are tightened if found otherwise, along with its log and index. The default
  data folder is 0700.

The text now also states what the code does that it previously omitted:
photos added by others are scanned; excluding a person can miss a face; agents
granted access to people see names and who appears in which photos, and what
they read goes wherever the agent runs; an agent with access to the owner's
browser, terminal or files sees what the owner sees; backups copy the
database; what withdrawal deletes and does not delete (albums created from
suggestions, share names written by the owner); and what "paused" means. Its
version changed accordingly, so no earlier acceptance covers it.

### 47. Face templates encrypted at rest with a keychain key (done)
The owner approved the consent text (the draft line was removed, which changed
its version again) and requested the two protections left open by #46. The
first: every face template is encrypted with XChaCha20-Poly1305, with a fresh
nonce per template and bound to its photo, under a 256-bit key the library
never writes to its folder (`tessera-store/src/seal.rs`). The daemon stores the
key in the system keychain through the `keyring` crate, which is pure Rust, so
the Secret Service needs no C library (`tessera-server/src/keychain.rs`).
`TESSERA_FACE_KEY_FILE` names a key file instead, for computers without a
keychain.

Enabling faces creates the key and reads it back before anything is
recorded, every start loads it, and disabling faces destroys it **first**, so
every copy of the database (backups, synced folders) contains templates that
can no longer be decrypted. A keychain that is locked at startup pauses faces
(`paused: "key_unavailable"`). Disabling still works, and a key that could not
be destroyed at that point is destroyed at the next start. If the keychain
loses the key, only the templates are lost: faces the owner worked on become
*earlier* faces and are detected again with their names kept. A library from
before encryption is encrypted in place and its plain templates are scrubbed
from the file. Only the face pass needs the key; person shares, the People
screen and carrying people across a new detector never read a template.

Tested: the store (`seal_tests`: ciphertext on disk, nothing written or read
without the key, wrong key refused, legacy data encrypted in place, lost key),
the daemon (`the_face_key_lives_in_the_keychain_across_restarts`: restart,
lost key, locked keychain, leftover key destroyed), and a release daemon with
the real GNOME Keyring: all 19 templates encrypted (`TFS1`), the key stored in
the login collection under a random name, still present after a restart, and
removed from the keychain when faces were disabled from the interface.

### 48. Any local account could use the API (done)
The second protection: a login (`tessera-server/src/login.rs`). On Linux every
connection is traced at accept time to the account that opened it
(`/proc/net/tcp`), and connections from other accounts are refused. Requests
are then authenticated with a random token stored in `api.token` (0600), sent
as `Authorization: Bearer` by agents and scripts, or as a cookie (`HttpOnly`,
`SameSite=Strict`) that the browser obtains with a **one-time code**:
`tessera open` reads `login.code` and opens `/login#<code>`, so the token never
appears on a command line, which every account can read. The app removes the
code from the address bar and history immediately, and a used code is
rejected. The app's static files and `/api/health` need no login; everything
under `/api` and `/mcp` does. A browser not opened this way sees "Tessera is
locked" with a field for the token. `tessera token` prints the token for HTTP
agent harnesses. Tested: `login_tests` (401 without credentials, Bearer and
cookie accepted, codes valid once, a real socket traced to the current
account, an untraced one refused), and a release daemon in headless Chrome:
locked, signed in through the launcher's link (checked with a stand-in
`xdg-open`, which received the code on its command line, not the token), and
the cookie not readable by scripts.

Not covered: the Tauri shell loads the app from its own origin, so the cookie
(same-site only) does not reach the daemon from it, and the shell would need
to pass the token. On systems without `/proc/net/tcp` (macOS, Windows), other
accounts cannot be identified, and only the login keeps them out.

### 49. One API token allowed any agent to impersonate another (done)
After #48 every HTTP agent signed in with the owner's single token and
identified itself in `X-Tessera-Agent`, so a harness with the token could
claim to be any agent the owner had granted the face tools. Each agent now has
its own token, created on the Agents screen and shown once
(`POST /api/mcp/tokens`; migration **0033** stores a BLAKE3 hash, never the
token). A token binds a harness to *that* agent: naming another agent in the
header is refused, as is using another agent's session. It only works for
`/mcp`, since the rest of the API is the owner's interface with no grants of
its own, and signing it out locks it out from the next request. The owner's
token still has full access, for the owner's own scripts. Tested:
`login_tests::an_agent_signed_in_as_itself_cannot_borrow_another_agents_grants`,
and on a release daemon: a token created on the Agents screen in headless
Chrome was refused over HTTP on `/api/people` (403) and under another name
(403), connected as itself, was not present in the database file, and was
refused after sign-out (401).

The consent text gained the sentence the owner approved ("Templates are stored
encrypted, with their key in your system keychain, which turning faces off
destroys."), so its version changed and consent is requested again.

### 50. Sensitive photos could not be shared or unmarked (done)
Spec §9.1: sensitive photos are excluded from every grant *unless explicitly
added*, and tiers are automatic *and overridable*. Neither was implemented: no
share could include a sensitive photo, and the owner's interface had no way to
mark a photo as not sensitive (only the agent tool `set_sensitivity` could).

- **Explicit inclusion.** `Scope.sensitive` lists sensitive photos the owner
  chose for one share, `policy::admits` lets exactly those through, and
  `policy::sensitive_held` tells the share form which photos the scope
  withholds. The form shows them blurred and marked "held back", and a tap
  includes one. `grant` refuses a choice outside the scope, a photo that is not
  sensitive, or a vaulted photo. The choice is part of `Scope::key`, so the
  relay never seals it under another share's keys
  (`tessera-share/tests/sensitive.rs`).
- **Owner override.** `PUT /api/photos/:id/sensitivity` and a control on the
  photo's screen. The owner's choice is a `sensitivity:` correction
  (owner-only, since undoing it changes what shares contain) that undoes to the
  previous tier, and the OCR and appearance passes no longer raise the tier of
  a photo the owner classified (`store::owner_tiered`;
  `ocr_pass_tests::the_owners_not_sensitive_holds_against_a_reread`).

Tested on two paired release daemons in headless Chrome: an album of three
with one sensitive photo previewed as two, with the sensitive one shown blurred
and withheld; once chosen, the preview showed three; after sharing, the peer's
hub listed three, and the share read "Insurance · 🔒 1 sensitive photo you
chose".

**Also fixed:** the person share note still said a person share is named after
the person unless renamed (no longer true since #46), and the doc comment of
`BrainStore` described the owner-only list.

### 51. Shares could not be edited (done)
Changing a share's contents required revoking it and creating a new one, so
the peer saw one share disappear and another appear, and the owner could not
see what the peer would lose. "Change…" on a live share now opens the share
form filled in with its scope (`draftOf`) and shows before saving what the
peer would gain and lose ("Spouse would gain 0 photos and lose 2 photos — 1 in
all. What they already received stays with them.").
`PUT /api/share/shares/:id/scope` runs `policy::edit`, which applies every
rule a new share must satisfy (`grant` and `edit` now share one `check`),
keeps a contributing share's landing album while the scope still includes it,
and refuses member shares of a space. The relay needed no changes: collections
are keyed by scope, so the share moves to its new collection and the old one
is removed when no share uses it (`tests/edit.rs`, live and through a relay
with the owner offline). Tested on two paired release daemons in headless
Chrome: changed from "Insurance" to "Portraits", and the peer's hub listed one
photo.

QR pairing, the next item, depended on the phone app: invites were already
designed to fit in a QR code (base32, alphanumeric mode), but nothing could
read one, since the companion app was Phase 3 and Firefox on Linux has no
barcode reader.

### 52. Originals were only downloaded when opened (done)
With the owner offline, a peer could browse a share only as far as the relay
allowed: previews were collected and originals fetched on demand. If the relay
was also down, an original that had never been opened could not be opened. A
share that includes originals can now be kept locally: a setting on the share,
stored in the mirror, makes every sync download its originals in advance
(`SyncReport.originals`). Turning it off deletes the originals kept only for
this purpose and keeps the previews. See "Keeping a share offline" in
`docs/sharing.md`.

**Also found:** the screen showed "0 of 2 here" after the relay had already
delivered both, because it never refreshed. It now refreshes every few seconds
while any originals are still missing.

### 53. Internet mode depended on one company's servers (done)
The owner stated that the project must be decentralized: no project-hosted
relays (the spec's Together tier) and no other central services. A review
found that internet mode used iroh's `N0` preset, with Number 0's DNS server
to find every hub and Number 0's relays to cross routers. Hubs and relays are
now found through the BitTorrent Mainline DHT (by relay only: a DHT record
contains the relay, never an IP address; this entry originally omitted that
and was corrected on 2026-12-08) and mDNS (`iroh-mainline-address-lookup` and
`iroh-mdns-address-lookup`, both open crates from n0 for iroh 1.x). Hubs
connect directly, and use an iroh relay only when the owner names one
(`TESSERA_NAT_RELAYS`). The cost, documented in `docs/sharing.md`, is that two
hubs behind routers that will not open a port can only connect through a
relay: the owner's mailbox relay or an iroh relay they name. Tested in
internet mode with release builds: the hubs paired and shared live, the relay
was reached by key alone, and neither daemon held a TCP connection. The README
and the package README no longer mention project relays.

### 54. Hubs behind closed routers could not connect live (done)
Without third-party relays (#53), two hubs whose routers both block direct
connections could only share through the owner's mailbox. The owner asked for
the Tessera relay to forward live connections, with no configuration.

`tessera relay` now runs iroh's relay server (`iroh-relay` with the `server`
feature) next to the mailbox, on TCP 3340, and reports its address: the
address it detects, preferring a public one (with `--host` for use behind a
router, plus `--live-port` and `--no-live`). A hub asks its relay
(`Request::Live`, which older relays answer with `None`), checks that the port
is reachable, and sets it as its home relay on every relay cycle, so nothing
needs to be configured and a moved relay is followed. Every hub in internet
mode supports relays with an empty list of its own, so a peer connects through
whichever relay the hub's address names, learned from the invite or the DHT.
There was no domain and no certificate at this point: the connection to the
relay was plain HTTP, carrying the two hubs' own QUIC traffic. A relay
restricted to named owners admits the owners, the hubs they allow, itself (its
mailbox is also reached through it; the first version blocked it, which
`tests/live_relay.rs` caught), and newcomers while an owner's invite is open
(`Request::Expect`, sent by `Hub::invite_carried`).

Tested: `tests/live_relay.rs` with every endpoint reachable only through the
relay (`Network::Relayed`): paired, listed and fetched the original unchanged,
and a newcomer was refused nine times with no invite open and admitted once
invited. With release binaries in internet mode: the relay reported its
address, the owner adopted it as home relay automatically, its invite named
it, and the peer paired with no configuration.

### 55. The relay connection used plain HTTP (done)
The owner asked for communication between hubs to be secure. The live relay
connection (#54) was plain HTTP: the content was the hubs' end-to-end QUIC,
but anyone on the path could see which keys communicated and impersonate the
relay to drop traffic. The relay now serves TLS with a certificate it creates
once and keeps (`live-cert.der`, key 0600), and hubs trust it by fingerprint,
received only through authenticated channels: the relay address the owner
pastes now ends with `#<fingerprint>`, the relay answers `Live` signed with its
own key, invites include the inviting hub's relay (`Invite.relay_tls`), and
pairing includes the redeeming hub's (`Request::Pair.relay_tls`), with each
hub vouching only for the relay its own address names. `PinnedVerifier`
rejects any other certificate for a vouched host and verifies unvouched hosts
against public CAs, so a self-signed impostor is rejected everywhere.

Tested: `tls` unit test (persisted certificate, wrong fingerprint rejected,
per-endpoint pins), `tests/live_relay.rs` (paired and fetched over TLS through
the relay; a hub given the same invite *without* the fingerprint rejected the
relay, on a relay that admits anyone, so only the certificate check applied),
and release binaries: plain HTTP to the port fails, HTTPS fails standard
verification, the served certificate is the stored one, and two hubs paired
with the invite vouching for the relay.

### 56. Home relays required manual port forwarding (done)
`tessera relay` now asks the router to forward its live port (UPnP, NAT-PMP or
PCP, through iroh's `portmapper`, which renews the mapping) when the machine
has only a local network address, and advertises the router's public address
and external port. Not yet tested against a router that supports these
protocols, since the development network's router supports none of them; in
that case the relay explains the manual steps. See "Port forwarding for a
relay at home" in `docs/sharing.md`.

### 57. Multiple relays, and relay replacement (done)
A hub can name several relays. Each is published to and tracked separately
(migration 0034), peers fall back through the list, live connections use all
of them, and an unresponsive relay is skipped for 30 seconds instead of being
waited on twice per request (the fallback test went from 180 s to 16 s).
**Also fixed:** a relay that replaced another was never sent what the first
one held. See "Multiple relays" in `docs/sharing.md`.

### 58. Hubs behind routers could no longer connect directly (done)
Removing Number 0's relays (#53) also removed the service that tells a hub its
public address, which two hubs behind routers need to connect directly, so
they connected through the relay instead. `tessera relay` now provides this
itself (QUIC address discovery on UDP 7842, with the same pinned certificate
as the live port; `--no-discovery` disables it), and hubs query the relays
they connect through. **Also found:** a relay querying itself would have
counted its own answers. See "No one in the middle" in `docs/sharing.md`.

### 59. Pairing by QR code and four-word code (done)
The spec describes pairing by "QR code or short-lived pairing string". An
invite can now also be shown as a QR code, which the other hub reads from its
camera or from an image, and as four BIP 39 words to read aloud: the first two
locate the inviting hub through the Mainline DHT, and all four form a SPAKE2
password under which the invite is transferred (three attempts per code, each
audited). All three forms are the same invite, so it can still only be used
once. Tested against a local DHT in the test suite, and on the public DHT
between two release hubs in headless Chrome: the words appeared in under two
seconds, and entering them on the other hub paired the two. The QR code is
dense, since an invite contains its hub's addresses, but was read back
exactly. See "Pairing" in `docs/sharing.md`.

### 60. Linking a paired hub to a person (done)
The owner can specify which named person a paired hub belongs to (or none),
and a hub whose name matches someone prompts a question. It is face-layer data
throughout: referenced by person key, hidden and refused while consent is not
current, never sent or given to an agent, removed on unpair, and deleted and
scrubbed with the face data. The consent text gained four clauses describing
this, which the owner approved, and the draft line was removed again. Its
version changed, so every library asks for face consent again before anything
involving people runs. See "Linking a hub to a person" in `docs/sharing.md`.

**Phase 4 is complete.** Compared with the spec's Phase 4 row: pairing
(invite, QR, short code, linked to a person), grants (role × content × memory
× scope − exclusions), vault and sensitivity enforcement, the per-peer audit,
`mcp_exposure` (the agents setting), encrypted collections, revocation, shared
spaces and their first artifacts (stories), the circles with their time
scrubber, rediscovery, and face data excluded from every payload. "Together
tier ships" is replaced by the owner's decentralization principle (see "No one
in the middle" in `docs/sharing.md`): there are no project-hosted relays, so
sharing through one's own relay, or a friend's, is the complete feature, at
no cost. The limitations listed in `docs/sharing.md` are documented design
choices, not remaining Phase 4 work.

### 61. Faces on by default; consent only for sharing people (done)
Owner's decision (2026-11-04): using Tessera on one's own computer requires no
consent, only sharing does, and consent once given is not requested again
because the library restarted or the wording changed. Protection is not the
reason for the consent step either: the owner wants all data protected as well
as face data.

- **On by default.** Faces run at every start unless the owner turned them off
  (`library_meta.faces_off_at`, written by `forget_faces` in the same
  transaction as the deletion). The detector loads in the background, so the
  first model download blocks nothing (`paused: "loading"`), and under the
  pass lock, so turning faces off during loading always takes effect.
  `POST /api/faces` turns them back on with one action, or retries.
- **Off persists.** Turning faces off deletes everything as before (the key
  first, then every face, name, hub link, agent record and the consent, then
  the file rewrite), and the setting now persists across restarts.
- **Sharing people asks once.** `docs/faces-consent.md` is now the consent to
  share people: a share or space that includes a person, a new member of a
  person space, and agents granted the face tools all require it
  (`may_share_people`). It is requested on the Faces screen or inline where
  needed (the share form, a new space, adding a member, an agent's face tools)
  and kept until faces are turned off. Its version is recorded but not
  compared, so later edits do not ask again. Excluding a person never requires
  it.
- **`docs/faces.md`** describes what faces do, shown on the Faces screen: the
  same commitments as the consent text (what is stored, why, where, for how
  long, and what turning faces off deletes) without the consent wording.
- Local uses, such as people suggestions on the owner's screen, which person
  a hub belongs to and a person's hubs, require only that faces are on.

The spec's "opt-in, off by default" (Design Law 7) and "the owner is an
Illinois user" were corrected to match. Tests:
`faces_are_on_without_asking_and_off_stays_off`, the face-key restart test
(which now starts faces without consent), the store's
`turning_faces_off_destroys_every_face_and_name_and_stays_off`, and the agent,
share, space and hub-link tests under the new rules.

### 62. Encryption at rest for all library data (done)
Owner's requirement: all data as secure as face data. The library database is
encrypted in full (SQLCipher, bundled with a vendored OpenSSL), thumbnails are
encrypted and stored under opaque names, the hub key moves into the database,
every delete overwrites data (`secure_delete`), the write-ahead log is
truncated every five minutes, and every model file is checked against its
fingerprint. The key is the owner's 24 recovery words, chosen (option 1 of
three) so that they open any backup ever made, since the key never changes. A
library whose key is not available starts locked and is opened with the
words, and a library whose keychain cannot store a key stays unencrypted and
says so, rather than risk locking the owner out. See `docs/security.md`,
including what it did not yet cover at the time: photo files Tessera stores
itself (received, mirrored, rescued, edits), addressed in #71.

Tests: `library::tests` (a new library encrypted, and a backup restored
elsewhere with its words; an existing library encrypted in full with search
intact and its old file overwritten; no keychain leading to an unencrypted
library, then encrypted later; an interrupted encryption completed or
restarted), recovery words parsed regardless of formatting with a swapped word
detected, sealed files and thumbnails, and fingerprints. End to end on a
release build: a library from the previous build was encrypted on start
(random header, its names gone from the file bytes, ten thumbnails sealed, the
hub identity kept), then a copy restored into an empty folder with an empty
keychain started locked, was unlocked in the app with the words typed in
capitals, and showed the name given before the backup.

### 63. Face processing by jurisdiction (done)
Owner's decision (2026-11-04): ask where the owner lives; in Illinois faces
start off, and responsibility for obtaining consent is placed on the user.

- **Location** is asked once in the app (guessed from the time zone only where
  that is reliable, never in the Americas, where it cannot distinguish
  Illinois from Texas). Until it is answered, no photo is scanned
  (`paused: "region"`), and every screen says so. It can be changed, and
  moving to Illinois stops the detector.
- **Illinois**: faces stay off until the owner confirms
  `docs/faces-illinois.md`, accepting that obtaining each person's written
  release is their responsibility, and that they keep the releases and delete
  anyone who asks. The confirmation is recorded with its version and time and
  deleted with everything else when faces are turned off, so turning them on
  again asks again.
- **Retention schedule**: people who were never named are deleted three years
  after they were last detected (or one year, at the owner's choice), checked
  every six hours under the pass lock. Photos stay marked as scanned, so the
  faces are not detected again until a new detector processes them.
- **Forget a person** (on their page): deletes every face, the name, their
  key, the hubs linked to them, corrections and suggestion answers naming
  them, and agent queries about them. **Export** what is known about them as
  JSON, never including templates or face positions.
- **Destruction record** (migration **0036**): dates, reasons and counts, never
  names, kept when faces are turned off as evidence.
- **`docs/biometric-policy.md`**: the published retention and destruction
  policy, shown in the app.
- The share form notes that showing photos of a person requires their consent
  in some jurisdictions (right to one's image).

`docs/compliance.md` is the checklist for everything else: what is done, what
the enterprise tier needs and what must be settled before selling. Test:
`faces_follow_the_law_where_the_owner_lives_and_keep_their_schedule`. On a
release build, an existing library waited for its region, paused in Illinois
with its 19 faces kept, and resumed once the owner confirmed.

### 64. Federated MCP passthrough and cross-hub graph (done)
The first part of Phase 5 (owner's choice, 2026-11-09), built on the existing
passthrough for search and viewing (`Ask`, `Look`):

- **`Summary` on the wire** and `get_peer_summary`: a summary of a share with
  the count, time span and photos per month, plus places and busiest days at
  `facts` only. It is computed from `entries`, so it never reveals more than a
  listing, it is refused when agents are not allowed, and it is recorded in
  the owner's audit log.
- **`search_everywhere`**: searches this library (under `search_photos`'s
  grant) and every share open to agents, with results separated by owner.
  Shares with dates only are skipped and reported.
- **`list_hubs`**, the hub directory: paired hubs, what is shared with each and
  their spaces. It is local and sends nothing, and which person a hub belongs
  to is only included for agents allowed to see people data (`sees_people`).
- **Cross-hub circles**: `/api/circles` includes `hubs` (with the linked person
  while faces are on) and `spaces`, and the interface places each hub on its
  person's circle and connects a space's hubs with a dotted line.

No people data or graph crosses the network: the cross-hub graph is this hub's
knowledge of its own pairings, not a merge of two face layers. Tests:
`an_agent_reads_a_share_in_sum_only_by_what_it_carries`,
`search_everywhere_asks_each_place_and_keeps_the_answers_apart`,
`a_peer_summary_and_the_hub_directory_are_granted_like_the_other_peer_tools`,
and the server's passthrough, hub-link and space tests.

### 65. Exports and content receipts (done)
The second part of Phase 5: exports and content receipts (spec §13.2, §14.1;
`docs/exports.md`), in a new crate, `tessera-export`, with no AI dependencies.

- **Receipts.** Every photo gets a receipt signed by the hub, recording its
  content and import time (`receipt`, migration 0037; signed first in every
  enrichment slice, in microseconds each). A photo's panel checks the receipt
  against the file on disk and reports when the file has changed or is
  missing. `/api/receipts` returns the Merkle root of all receipts: one value
  that fixes every receipt in time without revealing anything about the
  photos.
- **Exports.** `captions.jsonl`, `graph.jsonld`, `questions.jsonl`,
  `corrections.jsonl`, `receipts.jsonl` and optional originals, under a
  manifest that lists every file by hash, signed by the hub and stating the
  allowed use. Exports are written next to the library; the daemon accepts no
  destination and sends nothing. "Check it" re-verifies every byte.
- **Exclusions**, defined in one file: anything in a vault (locked or not),
  sensitive photos unless selected, together with any summary covering one,
  all face data, paths and coordinates, placeholder captions, and any
  original whose file no longer matches what was imported.

Running it on twelve real pole photos found issues the tests had missed: the
graph file reported "0 records" while containing twelve photos, and a build
without a description model wrote three empty files without explanation.
Empty datasets are no longer written, and the screen explains which were
skipped and why.

Tests: `an_export_is_what_the_library_knows_and_checks_out`,
`the_vault_never_leaves_and_sensitive_only_when_told`,
`a_stand_in_caption_is_not_exported_and_a_changed_file_is_not_copied`,
`an_export_is_made_listed_checked_and_deleted`,
`every_photo_gets_a_receipt_that_notices_a_changed_file`.

Not built: C2PA manifests (added with Studio in #66), anchoring the root with
a public timestamping service (the owner should choose where the hash is
sent), inclusion proofs, and a receipt in MCP's `get_photo_details`. An
exported original contains whatever is in its pixels and EXIF, including a
pole photo's printed coordinates; only the datasets omit coordinates.

### 66. Studio and C2PA content credentials (done)
The third part of Phase 5: Studio and C2PA (spec §11, §14.1, Design Law 8;
`docs/studio.md`).

- **Labeling first.** A derived photo now records what created it, whether a
  trained model generated any part of it, and whether its file contains a
  credential (migration 0038). Tiles carry a badge wherever photos are listed,
  shares include `made` at every level, and exports exclude generated images
  from the caption dataset. **The generated label is permanent**: anything
  made from a generated image is also generated.
- **C2PA.** Every saved draft, whether a caption overlay or a Studio result,
  is written with a signed manifest inside the file (`c2pa` 0.92, pure-Rust
  cryptography, no network features). The library signs with a certificate it
  creates over the hub key, so a paired hub's credential reads "signed by
  Laura's library". `GET /api/photos/:id/provenance` reads the credential of
  any file.
- **Studio.** The `Studio` interface in `tessera-ai`, and `PixelStudio`
  (restore, five styles, expand), which performs pixel arithmetic only and is
  labeled *edited*. Drafts use the existing preview and keep flow. Three MCP
  tools (`restore_photo`, `stylize`, `expand_photo`), off by default, have
  their own category.

Issues found when running it on real pole photos:

- The draft was rendered **behind** the photo panel, so "Draft" appeared to do
  nothing, and a 12-megapixel draft was displayed 3000 px wide, pushing Keep
  and Discard off screen. (The second issue had affected caption drafts since
  they were built, because they had only been tested on 480 px images.)
- Saving an edit of `MAW_322_….jpg` created a ticket asset named
  `MAW_322_… (EDITED)`, because the capture-app naming rule did not recognize
  Tessera's own suffix. A copy is now treated as showing the same asset as its
  original.
- A "sketch" style produced noise on foliage. It was reworked and renamed
  **ink**, which describes it accurately. The poster style produced speckles
  because three channels were rounded separately; it now quantizes lightness
  and keeps color.
- Writing the tests exposed a way to remove the label: a plain filter applied
  to a generated image was labeled *edited*.

Release build at 12 MP: restore 1.0 s, poster 1.5 s, ink 1.1 s, expand 2.1 s.

Tests: `a_made_picture_says_so_under_the_hubs_own_key`,
`a_picture_changed_after_signing_no_longer_holds`,
`the_owner_restores_a_scan_and_the_kept_copy_says_what_it_is`,
`a_generated_picture_says_so_everywhere_for_good`,
`studio_asks_for_one_thing_and_refuses_what_it_cannot_do`,
`an_agent_uses_studio_only_once_the_owner_turns_it_on`, the Studio unit tests,
and the two-hub share test.

**Generative provider**, behind the `studio` feature: Stable Diffusion 1.5
image-to-image on candle (`DiffusionStudio`), with watercolor, oil, pencil and
storybook styles. Weights are pinned by SHA-256 and downloaded on first use,
not at startup, and prompts are fixed in code. Verified through the live
daemon: 196 to 220 s per image on the test CPU, saved with an intact
credential and labeled generated. Running it showed why the label matters (a
second pole became tree trunks, and a pencil drawing gained palm trees) and
revealed two faults: at strength 0.55 it kept too little of the photo (now
0.45), and "pencil" came out in color until the model was given a grayscale
version of the photo.

Not built at this point: generative **restoration and outpainting** (which
need an inpainting model; restore and expand stay with the pixel provider,
which invents nothing), and **composites**, which need that model, the face
layer and a policy on whether a person may be placed into an image.
Outpainting was added in #70.

### 67. Bundled models replaced by owner-added providers (done)
Owner's decision (2026-11-16): users add their own AI providers ("brains") to
get AI features, choosing a local model or a hosted service per capability,
with a prominent warning before anything other than a local model receives
their photos, especially for vaults. See `docs/brains.md`.

- **No AI by default.** The daemon starts with every AI slot empty
  (`AppState::without_brains`). Descriptions, text recognition, tags, semantic
  search, faces and painted styles are off, as shown in the header, the
  enrichment panel and the Faces screen, until a brain is added. Nothing is
  downloaded at startup: a local model only loads from disk (`present()` checks
  without downloading) and is downloaded only when the owner presses *Get it*
  after seeing its size, publisher and licence.
- **Brains** (`tessera-core::ai_brain`, migration 0039): a local model, or a
  service using the OpenAI-compatible or Anthropic API
  (`tessera-ai::service`), with its key in the system keychain. Providers are
  held in slots that can be swapped at runtime, and assigning or removing one
  takes effect immediately.
- **Location detection**: loopback, private network or internet. Because every
  Ollama model on the development machine turned out to be a `-cloud` model
  served on `localhost`, Ollama is queried, and a model with a `remote_host`
  is classified as on the internet.
- **The warning**, enforced by the server: a remote brain can only be
  assigned with the current warning's version. Sensitive photos (including
  screenshots and documents, whose content is only known after reading) and
  vaults (unlocked ones only) are separate checkboxes, off by default. The
  work queues exclude anything not selected (`reach_sql`), and every photo
  sent is recorded (`ai_send`) and shown on the Brains screen, in the photo's
  panel, and as ☁ in the header.
- Images sent are re-encoded from pixels at no more than 1568 px, without EXIF
  or file names.

**Also found:** `start_enrichment` started a new worker on every call even
when one was running (the cell rejected the new worker, but its thread kept
running). This was harmless while the daemon called it once, but with brains,
two workers would have sent every photo twice. It now uses `get_or_init`.

Measured against a vision model already on the development machine
(Qwen3.6-35B-A3B under llama-server, as a local service): it read a pole
photo's printed overlay line by line, including the "Index number" that ocrs
had read as "naexnum", at about two minutes per photo, and tags in five.

Tests: `a_library_starts_with_no_ai_and_says_so`,
`a_brain_on_this_computer_needs_no_warning_and_reads_everything`,
`a_brain_off_this_computer_waits_for_the_warning_and_takes_only_what_was_ticked`,
and the `service` unit tests (addresses, request contents, reasoning removed).

Not built at this point: semantic search or painted styles through a service,
and detecting local servers other than Ollama that forward elsewhere. Search
through a service was added in #69.

### 68. Provider catalog and sign-in (done)
Owner's decision (2026-11-16): every model provider should be usable as a
brain after signing in. A catalog of twenty-nine providers by name (and any
other by address), and a sign-in step that validates the key with the
provider and lists its models (see "Signing in to a provider" in
`docs/brains.md`). Testing the real endpoints revealed issues a list written
from memory would have hidden: seven providers return their model list to
anyone, so an invalid key would have been reported as signed in. The list is
now requested a second time without the key, and the screen shows when a key
is still unverified. Two providers list no models at all. Test:
`signing_in_checks_the_key_and_lists_what_it_may_use`.

**Subscriptions** (same day): a plan has no key, and no provider allows
another program to sign in as its subscriber. Google suspends accounts for
this, so there is no Gemini route. Providers do ship their own apps, so a
subscription brain runs that app: Claude Code for a Claude plan and Codex for
a ChatGPT plan (`apps.rs`), limited to one image, with the sign-in never
visible to Tessera. Tests:
`claude_code_is_asked_about_one_file_and_may_read_no_other`,
`codex_is_given_the_picture_read_only_and_its_last_message_is_the_answer`,
`an_app_that_is_signed_out_says_how_to_sign_in_and_nothing_is_guessed`.

**Owner's requirements for subscriptions** (same day): sign-in happens from
Tessera, applies to Tessera only, and the model sees only what Tessera gives
it. Each app gets a private home in the library and is signed in from the
Brains screen, separately from the owner's own sign-in, and every request runs
under bubblewrap with one image visible. Test:
`a_confined_app_sees_its_one_folder_and_nothing_of_the_owners`, which failed at
first because the sandbox exposed `/`. Direct sign-in for Claude and Gemini,
as some other tools do, is not built and will not be, since both providers
forbid it and suspend accounts. Sign-in for Grok, Nous Portal, Qwen, MiniMax
and Copilot would require Tessera to register with each provider.

### 69. Follow-ups from the provider work (done)
- **Semantic search had no service option.** It now works over each photo's
  text through a service's embedding model (`words.rs`), re-embedding a photo
  when its text changes. Test:
  `a_service_searches_by_meaning_over_what_the_library_knows_in_words`.
- **A second brain at the same provider required the key again.** One key now
  serves every brain at an address, and it is deleted when the last of them is
  removed.
- **"Signed in" overstated Codex's state.** It only means a sign-in exists, not
  that it works, and the label now says so.

### 70. Painted expand (done)
Studio's expand now paints beyond a photo's edges with Stable Diffusion 1.5
inpainting (`DiffusionStudio::expand_by_painting`) when the painting brain's
inpainting model is installed, and composites the original photo back over
the center. The result is labeled generated. Verified on one real pole photo
(`examples/studio_demo … expand:16:9`, 209 s). It extended the photo's printed
map inset as if it were scenery, as noted in `docs/studio.md`.

### 71. Internal photo folders were not encrypted (done)
The database and thumbnails were encrypted (#62), but photos stored only in
the library's own folder were not: photos from peers, originals collected from
their shares, photos extracted from screenshots, and drafts and saved edits.
Each of these folders is now sealed in an encrypted library
(`tessera_core::sealed::seal_folder`, `read`, `write`, `shred`;
`tessera_server::held`). Files written there are encrypted with the file key
and named by a keyed hash, and every photo reader decrypts them, so decoding,
hashing, serving, sharing, exports and Studio use a single read path. Existing
files are sealed at the next start, before any pass reads them. Tests:
`held_tests.rs` (drafts and edits sealed and still served and thumbnailed,
existing files sealed and moved with markers left, an unencrypted library left
unchanged) and `sealed::tests`.

### 72. Shared originals revealed exact GPS locations (done)
The memory setting reveals at most the town to a peer, but original files
contained the GPS position to within a few meters. Every original that leaves
the hub now has its location removed in place
(`tessera_index::location::strip`, through `policy::original_to_send`): EXIF
GPS data wherever it appears, XMP `GPS…` properties, and a motion photo's
video location, with the file length and pixels unchanged. The result is
verified, and the file is refused if any location data remains. Location is
kept only when the owner enables "originals keep where they were taken" for a
share or space (migration 0040, `PUT /api/share/shares/:id/location`,
`/api/share/spaces/:id/location`). On the relay, originals with location form
a separate collection and stripped originals have different names, so
existing originals are replaced. Tests: `location::tests` (JPEG with XMP,
TIFF and RAW, HEIC without its marker, PNG checksum, motion photo, refusal)
and `a_shared_original_leaves_without_where_it_was_taken` (two hubs, the real
EXIF fixture). Checked against the owner's own field photos with the
`location_survey` example.

### 73. Right-to-image notice for all shares with images (done)
Every new share that includes images now states in the form that some
jurisdictions require a person's consent before showing photos of them.
Previously this was only shown for person shares.

### 74. Phone uploads, library side (done)
Phase 3, part 1 (spec §5.3, §16). A phone is a separate iroh node, paired once
and identified by its key. It is not a peer: it sees nothing and can only
upload. New crate `tessera-sync` (ALPN `tessera/phone/1`) provides
`PhoneInvite` (prefix `TESSERAPHONE1`, so it cannot be confused with a peer
invite), `Desk` (the library side, mounted on the hub's endpoint through
`Hub::start_with`) and `PhoneLink` (the phone side). The phone asks which
BLAKE3 hashes the library has, a thousand at a time, and uploads only what is
missing in 2 MB chunks. Each chunk is written before it is acknowledged, so an
interrupted upload resumes from the last chunk. The completed file is checked
against its hash, stored unmodified under `phones/<phone>/` and imported like
a file in a watched folder. In an encrypted library it is sealed, including
pending chunks, and `phones/` is one of `held::folders`. Uploads are tracked by
content (migration 0041, `phone` and `phone_sent`), so a photo the owner
deleted is not uploaded again, and unfinished uploads are discarded after 14
days. API: `GET /api/phones`, `POST /api/phones/invite` (invite and QR SVG,
valid for ten minutes) and `DELETE /api/phones/:id`, with a Phones screen in
the app. Tests: `tessera-sync` (invite, naming, chunks; `phone_to_library`:
pairing, uploading only new photos, resuming, single-use invites, unknown keys
refused, a damaged photo discarded, sealing, cleanup), `phones_tests` (through
the daemon API) and the store. The whole sharing stack, including
`tessera-sync`, cross-compiles for Android arm64 without changes.

### 75. Phone core library (done)
Phase 3, part 2. `tessera-mobile-ffi` (library `tessera_mobile`, UniFFI 0.33)
is the API the Android app calls, written in the same Rust as the library
side. `PhoneCore` stores the phone's key, the paired library and a hash for
every photo keyed by size and date (computed once, and the library asked once
about each). `sync` hashes new photos, asks about those the library is not
known to have, uploads the missing ones newest first, stops between photos
when requested and reports what remains, and forgets a library that unpaired
it. Photos are passed as detached file descriptors. `read_qr` decodes the
pairing code from a camera frame in Rust (rqrr), with no camera vendor
library. It cross-compiles for arm64 phones and the x86_64 emulator (NDK r29,
API 26), and Kotlin bindings are generated. Tests: `phone_core` (a real library
on loopback: pairing, uploading, restarting without re-reading anything,
counting a deleted photo, unpairing; stopping and resuming; decoding a QR code
from a rendered camera frame).

### 76. Android app (done)
Phase 3, part 3. `apps/android` is a Kotlin app over `tessera-mobile-ffi`
(JDK 21, Gradle 9.9.3, AGP 9.5.3, compileSdk 37, targetSdk 36, minSdk 26). It
pairs by scanning the Phones screen's code (frames decoded by the Rust core)
or by pasting it. It uploads through WorkManager, by default on Wi-Fi while
charging: every six hours, about a minute after new photos appear (a
MediaStore content trigger, re-armed after each upload), or on demand.
Originals are uploaded unmodified using `ACCESS_MEDIA_LOCATION` and
`setRequireOriginal`, photos are opened as detached file descriptors,
Android's multicast lock is held during uploads for mDNS, and the app's data is
excluded from cloud backup. `build-core.sh` builds the core and its bindings
before every Gradle build, copying only the core library (iroh's own cdylibs
are not needed).

Issues found on the emulator against a live library, and fixed:
- **The pairing code was 831 characters**, producing a dense QR code, because
  the invite was base32-encoded JSON (with the secret as a list of numbers and
  every address wrapped). A compact binary format reduced the same invite to
  247 characters.
- **A restarted library used a new port**, so the address a phone had stored
  became invalid and only mDNS could find the library, which fails on routers
  that drop multicast. The library now requests its previous port
  (`hub.port`; `tessera_relay::bind_on`, falling back to any port when it is
  taken), so phones and peers find it at the stored address.
- An error field named `message` conflicted with Kotlin's
  `Throwable.message`. It is now `why`.
- "Send now" was ignored while an earlier upload was waiting to retry.

Tests: `tessera-relay` `port` (the requested port, or another when taken);
invite round trips with every address type and a pin, with a dozen addresses
under 260 characters; and a code decoded from a 1280×960 frame rotated a
quarter turn, in grayscale on a textured background.

### 77. Testing on real hardware (done)
Tested on a Samsung Galaxy Tab S2 (SM-T813, LineageOS 22.2, Android 15) over
home Wi-Fi, against a temporary library on the owner's Linux computer, with
synthetic test photos only. Pairing by pasting took 0.1 to 1.2 s. The first
upload (three photos, 7.4 MB, one of them 5.5 MB) took about 24 s including
hashing, and every photo arrived unmodified with GPS. "Select photos" access
uploaded only the chosen photos. Unpairing, reinstalling and pairing again
uploaded nothing twice, and the new-photo trigger ran a minute after a photo
appeared, as configured. Issues found and fixed:
- **The computer's firewall blocked the phone.** ufw, enabled by default on
  many Linux desktops, dropped the phone's first packet to the library's port,
  because the phone initiates the connection and nothing on the computer
  requested it (a peer connecting to the library is blocked the same way). The
  emulator did not show this, because its traffic originates from the same
  computer. The Phones screen and the startup log now show the UDP port and,
  when ufw is active, the command to allow it, and the app's "could not reach"
  message points there.
- **Scanning crashed the app** on a build without a working camera (the
  system reported none): CameraX failed to start and the error was not caught.
  The scanner now tries the front camera when there is no rear camera, and
  falls back to pasting.
- **The photo permission prompt never appeared** after pairing, because
  notification and photo permissions were requested together and Android
  handles one request at a time. Photo access is now requested after the
  notification prompt is answered.
- **Pairing showed no progress** while running (up to 20 s when the library is
  unreachable), and the app did not log failure reasons. It now shows "Pairing
  with the library…" and logs each outcome (tag `Tessera`).
- "Last send just now" did not update while the screen was open.

Observed but not changed:
- **Pairing twice failed without explanation with the firewall open.** The
  library had been running overnight, and the app had started just after the
  tablet rebooted. After restarting the library and reinstalling the app, it
  paired on the first attempt and every time after. Which factor mattered is
  unknown, since the app did not log failures then. It does now, so this is
  worth watching for.
- **The tablet never counted as charging** when connected to a computer at
  100% ("Power connected: false" in the job scheduler while the battery
  service reported USB power), so uploads waiting for charging did not start.
  The app could show what an upload is waiting for.
- **Changing an upload setting drops a pending new-photo trigger** (the
  waiting job is replaced), so a photo taken just before waits for the
  six-hour upload.
- **That ROM's photo picker rejected all injected touches** ("untrusted touch
  due to occlusion" from a dimming layer) and had to be operated by keyboard.
  Real touches may be affected as well. This is a ROM issue, not an app issue.

### 78. DHT records without IP addresses, and a signed release (done)
Owner's decisions (2026-12-12), from the previous round:
- **Pairing-code records no longer contain IP addresses** when the hub is
  reachable through a relay. The record contains the relay and the fingerprint
  of its TLS certificate, and nothing else (`code::record`). The redeeming hub
  needs the fingerprint to connect to a relay with a self-generated
  certificate (without it the exchange fails, as `tests/live_relay.rs` showed
  with it removed), but anyone who knows the first two words can write the
  record, so the fingerprint is trusted only for the code exchange itself,
  made from an endpoint and key created for it and discarded afterwards
  (`Hub::ask_by_code`). The hub itself trusts the relay only on the authority
  of the invite the code opens. A hub without a relay still publishes its
  addresses, since there is nothing else to publish.
- **The record is withdrawn** (overwritten with an empty value, only if it is
  still the record this hub published) once the code is used, runs out of
  attempts or expires (`Rendezvous::forget`). The last failed attempt now
  consumes the code immediately rather than at the next attempt. Records are
  not withdrawn if the hub stops first, since those codes existed only in
  memory, but the DHT drops the record within about two hours.
- **The phone publishes nothing**: it looks up the library in the DHT and over
  mDNS, but is neither published in the DHT nor announced on the local
  network (`tessera_relay::bind_dialler`). The hub's temporary code endpoint
  is created the same way.
- **Signed release builds of the app.** The owner's key (RSA 4096, valid for
  10,000 days, generated on the owner's computer) is stored in
  `~/.config/tessera/android-signing/` with a properties file that names it,
  outside the repository. `assembleRelease` signs with it when present and
  builds unsigned otherwise (`TESSERA_SIGNING` or `-Ptessera.signing` select a
  different file). If the key is lost, later releases cannot update installed
  copies, so the owner is responsible for backing it up. The first release APK
  is 27 MB (the debug APK is 38 MB), signed with APK Signature Scheme v2,
  certificate SHA-256 `04c9d223…7322968`. R8 minifies it, with the core's
  bindings and JNA kept intact. On the test tablet it installed, cold-started
  in 0.8 s and loaded the core, and pairing with a fabricated invite for an
  unused address failed after 11 s with the core's own error (`Offline`,
  "Nobody did not answer") shown in the app, as in a debug build. It was then
  uninstalled.

### 79. Initial Dependabot alerts (done)
Enabled on 2026-12-12 as part of the repository's GitHub setup, with 28
alerts: 22 fixed and 6 dismissed.
- **Updated:** `rustls` 0.23.41 → 0.23.49 (five advisories; it handles every
  iroh connection, including sharing, relays and phones) and `cookie` 0.18.1 →
  0.18.4, both within their semver ranges, and the desktop build tools: Vite 5
  → 6.4.6 with esbuild, PostCSS, nanoid and browserslist (eleven advisories,
  all in the dev server and build; the shipped interface is static files
  served by the daemon). `npm audit` reports nothing remaining.
- **Not reachable, and dismissed:** `zip` 8.6.0 (five advisories, one critical)
  comes only through `candle-core` 0.11, the library used for local models,
  which requires `zip` 8, while every fix is in 9. Candle builds it without
  optional features (no deflate, AES or legacy decoders) and only reads a
  PyTorch `.bin` held in memory, never extracting to disk, which is where the
  file overwrite and symlink issues are. `rsa` 0.9.10 (the Marvin timing
  attack, with no fix released) comes through C2PA, and Tessera signs with
  Ed25519: RSA is only used to verify other signatures with a public key,
  while the attack requires a private key. Both were dismissed on GitHub with
  these reasons.
- **rustls 0.23.48 deprecated its *ring* backend** (no post-quantum key
  exchange), which clippy reported as an error. iroh uses *ring* for every
  connection, so the relay's TLS stays on it as well (`tls::crypto`) and will
  move when iroh does.
- **The Android app is built in CI** (`android.yml`): a debug build and lint
  run whenever the app or the four crates its core depends on change.

### 80. Android releases for F-Droid
Owner's decision (2026-12-13): distribute the app through F-Droid first and
the Play Store later. F-Droid builds every release from source. With a
reproducible build it distributes the developer's own signed APK, so copies
from F-Droid and from the release page can update each other. Prepared so
far:
- **Reproducible release builds.** The core embedded the builder's cargo home
  in about 740 panic-location paths. `build-core.sh` now records them under
  `/cargo` and the checkout under `/tessera`. The app names its Rust version
  (1.100.1) in `apps/android/rust-toolchain.toml`, so a rebuild after the
  next Rust release still matches. Gradle passes the NDK named by
  `ndkVersion` to the core's build, and the core is built from `Cargo.lock`
  only. Two unsigned builds, one in a fresh clone with its own cargo home,
  were identical, and so was the owner-signed release without its signing
  block.
- **No dependency info block** in the APK (F-Droid rejects it).
- **The store listing** in `fastlane/metadata/android/en-US` (title,
  descriptions, a 512 px icon, release notes for version code 1).
- **A build recipe** in fdroiddata's format
  (`tools/package/fdroid/app.tessera.phone.yml`): rustup and cargo-ndk 4.1.2
  in `prebuild`, the core built by Gradle after F-Droid's source scan, NDK
  r29, the release certificate's SHA-256, and update checks on tags
  `android-v*`.
- **Dependencies checked against F-Droid's inclusion policy**: AndroidX,
  CameraX, WorkManager, kotlinx-coroutines and JNA, all from Maven Central or
  Google's repository, with no Play Services or Firebase. The only compiled
  code in the repository is the Gradle wrapper. JNA's and CameraX's native
  libraries are limited to the app's two ABIs. The core's OpenSSL (for
  SQLCipher, via `tessera-relay`) is compiled from source, so the build server
  needs `perl` and `make`.

## Next

- **Remaining phone testing.** Not yet tested on real hardware: mDNS on a real
  Wi-Fi network (the computer's firewall only allowed the library's port),
  scanning a code from a laptop screen with the camera (the tablet's build has
  no working camera), and Doze. On the emulator, a freshly started app's first
  large upload took about 75 s, compared with 3 s for the same core on the
  computer; on the tablet the first upload took about 24 s.
- **F-Droid submission** (80). Waiting on the owner: F-Droid only builds
  published source, so the repository would have to be public. After that,
  the first release is tagged `android-v0.1.0` with its signed APK attached
  on GitHub, and the recipe is submitted as a merge request to fdroiddata.
  The listing has no screenshots yet; they need synthetic photos.
- **Play Store**, after F-Droid. It needs a developer account, an app bundle
  (AAB) and Play App Signing or an upload key, a privacy policy and the data
  safety form.
- **Post-quantum key exchange**, once iroh moves off *ring* (79).
- **Candle on `zip` 9.** When `candle-core` moves to `zip` 9, update it, which
  also resolves the dismissed `zip` alerts (79).
- **iOS**, later, using the same core.
- **Videos from phones.** The library imports photos only; phone videos depend
  on video support in the library.
- **The rest of Phase 5.** Studio composites (inpainting is done, but
  composites still need the face layer and their own consent design),
  generative restoration (needs a damage mask) and the enterprise backend
  (spec §16). A cross-hub graph showing a peer's people (with their owner's
  consent, per share) is not built: it would send face-layer names across the
  network and needs its own consent design.
- **Semantic search scans every embedding**: 82 ms at 50,000 photos, so about a
  second at 500,000. Add an index when measurements call for it.
