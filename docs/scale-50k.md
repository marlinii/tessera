# Fifty thousand photos

Phase 1's milestone is "import a 50k-photo folder… UI browsing smoothly", and
nothing had ever been run past 831. This is what happened when it was, on a
12-core desktop with an NVMe disk.

The library was built from the real field library (2,949 photos, two cameras,
five filename schemes) so the shape of the work is the shape of real work:
50,000 photos in day-named folders across three years, 15,000 byte-identical
duplicates in a "Backup copy" tree, bursts of two to four frames seconds apart,
and 12 files that cannot be read. Two compromises, both deliberate: photos are
re-encoded smaller so 50,000 fit on the disk (a quarter stay at the cameras'
full 12 megapixels, which is what anchors the decode cost), and pixels repeat
across copies, so nothing here measures *perceptual* near-duplicate detection.

## What it cost

| | at 50,007 photos |
|---|---|
| Import, before | 4 h 01 m (3.5 photos/s) |
| Import, after | **49 m** (17 photos/s end to end; 31/s with nothing else running) |
| Database | 451 MB |
| Thumbnail cache | 1.6 GB |
| Daemon memory | 1.06 GB at start, 1.35 GB at 50k, 1.70 GB peak |
| Duplicates skipped | 15,000 of 15,000 |
| Unreadable, kept and recorded | 7 |

Enrichment is the long pole and always will be: four real models over 50,000
photos ran at about 160 photos/minute, so a library this size takes roughly two
days to enrich fully. That is honest work, it survives restarts, and the
interface now says which pass is running and how far along it is.

## What broke, and what it cost to fix

**The grid drew every tile it had ever been given.** At 4,112 photos that was
9,276 DOM nodes, growing linearly — about 113,000 at fifty thousand, all laid
out on every frame while the owner looks at twenty. Rows now carry their offset
and only those on screen exist: **650 nodes, flat**, with heap and layout time
flat too, measured over 30 pages at both 16,729 and 50,007 photos.

**A timeline page took 509 ms.** Collapsing bursts asks, per page, which frames
each burst holds and which is the keeper — and `live_photo_pair_id` had no
index, so each of those questions read all 50,000 rows. With a partial index:
**3 ms**, a 170× difference, and the first page went 267 → 2 ms.

**Listing entities took 1,339 ms.** It counted each entity's visible photos by
fetching its photos and then each photo: a query per photo, per entity. As one
grouped query: **110 ms**, and it holds up at 30,000 entities.

**Importing used one core of twelve.** Decode is 179 ms of a 179 ms photo. The
job queue already claimed atomically, so workers just share it: **5.6 → 31.0
photos/s**. Two hazards appear only once it is parallel — two workers racing on
the same bytes, and two writing one thumbnail — and both are covered by a test
now. Thumbnails are written beside their name and renamed into place, which
also means a power cut can no longer leave half a thumbnail cached forever.

**Progress cost 581 ms to report.** Six passes each scanned the photo table to
say how much they owed, and the scheduler asked twice a batch. Passes now
report what they claimed; the tally for the interface is computed at most once
every three seconds. Worth recording that the scheduler's share of this was
~1%, not the 30% predicted — the models dominate a slice, and the estimate was
wrong even though the cost was real.

**The sidebar listed every event.** 317 of them by the time it was noticed, and
it grows with use. Lists stop at eight with the rest one click away.

## What held up

Dedup: 15,000 hard-linked copies, every one recognised as the photo it already
had. Keyset pagination: unchanged at 50k. Search: 7 ms keyword, 82 ms semantic
across 50,000 embeddings — still a linear scan, and still under the spec's
"sub-second", but that is the number to watch next. Photo details and thumbnail
serving: ~1 ms. Memory: grew 300 MB over 50,000 imports and levelled off.

## What the new photos taught

The library grew from 831 to 2,949 real photos for this run, and the additions
carried cases the old set did not:

* **A second photographer** — an Apple camera beside the Samsung, in their own
  folders, with day names in four formats and a typo (`Ean 07_15_26 photos`).
  Both capture apps burn an overlay, so identification works on both: 65% of
  photos across all families.
* **Before/after work pairs** — `NJUNS-7005116_Pre.jpg` and `_Post.jpg`. The
  pixels do not say they are one job, and the burnt-in index numbers differed
  or were missing, so the library had them on two different poles or none. Of
  14 complete pairs, **0 were together**. Filenames are read now, with camera
  counters refused, and **all 14** are one thing.
* **A third of the tree was a copy of itself** — 1,051 redundant files,
  including a complete nested duplicate of the original library. Every one
  deduplicated.
* **A real HEIC**, which imports honestly, is listed under "could not be read"
  with its reason, and will be picked up when a decoder lands.

## Where to look next

* **Semantic search is a linear scan** of every embedding. 82 ms at 50k, so
  roughly a second at half a million. An index is the answer, and it can wait
  until the number says so.
* **Burst grouping walks the whole library** whenever a fast pass does work.
  It was not the bottleneck at 50k — the models are — but it is the one piece
  of the scheduler that still costs more the bigger the library gets.
* **Enrichment at two days** for a 50k library is the honest cost of four local
  models. Worth measuring how much of it is decode that the thumbnail cache
  could have served.
