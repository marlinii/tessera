# Sharing between hubs

Phase 4, spec §9.2 and §9.3. iroh provides the encrypted transport, and the
owner's grants decide what is allowed over it. The code is in
`crates/tessera-share`.

## Identity

A hub is identified by an Ed25519 key, created when sharing first starts
and stored in the library database, so it is encrypted with the rest of the
library and restored with it from a backup. Older libraries kept it in a
`hub.key` file, which is moved into the database and then overwritten and
removed. The public key is the hub's identity to every peer, and iroh
authenticates every connection with it during the handshake. Nothing above
the transport trusts a peer's claim about who it is: the key that connected
is the key that made the request.

### Pairing

There are no accounts; hubs pair. The owner creates an invite, an upper-case
base32 string (suitable for QR codes and for reading aloud) that contains the
hub's key, its addresses and a 16-byte secret. It is passed on out of band.
The first hub to redeem it is stored as a peer, and stores the inviting hub
in return. The secret can be used once, within ten minutes, and the hub
stores only its BLAKE3 hash, so a copy of the database cannot be used to
pair. A used, an expired and a forged invite all receive the same response.

The same invite can be delivered in three ways, and the first one used
consumes it:

- **As text**, pasted.
- **As a QR code**, rendered by the hub (`POST /api/share/qr`, an SVG) and
  read by the other hub from its camera (two frames per second) or from a
  screenshot (`POST /api/share/qr/read`, decoded with `rqrr`, images limited
  to 4096 px per side). Both run locally, and no image leaves the computer.
- **As four spoken words**, such as `top tiny clinic proof` (`code.rs`, the
  "short-lived pairing string" of spec §9.3). The words come from the BIP 39
  list of 2,048 words, each identifiable by its first four letters, which is
  all that needs to be typed.

#### Four-word codes

The first two words determine where to look: the inviting hub publishes its
location in the BitTorrent Mainline DHT under a key derived from them (BEP 44,
the same DHT where hubs publish their relays, so no server is involved). All
four words together are a SPAKE2 password. The hubs agree on a key only if
both used the same words, and the inviting hub sends the invite encrypted
under that key. The invite is then redeemed as if it had been pasted.

What the DHT record contains depends on whether the hub has a relay:

- **With a relay**, the record contains only the relay and the fingerprint of
  its TLS certificate, never the hub's own IP addresses. The redeeming hub
  has nothing else vouching for that relay yet, so it trusts the fingerprint
  only for this one code exchange, made from a separate endpoint and key that
  publish nothing. The hub itself trusts the relay only after the invite
  opened by the code vouches for it.
- **Without a relay**, there is nothing else to publish, so the record
  contains the hub's IP addresses, as many as fit. This is the only case in
  which Tessera puts a hub's own addresses in the DHT.

In both cases the record is overwritten with an empty value as soon as the
code is used, runs out of attempts or expires. A code issued just before the
hub stops is not withdrawn, but DHT nodes drop it on their own (BEP 44 allows
them to after two hours).

Someone who learns the first two words can read or overwrite the record, but
cannot test guesses for the rest offline: each attempt is a round trip with
the inviting hub, which allows three attempts per code and records each in
its audit log. DHT nodes only see the key derived from the first two words.
The password is never stored in the DHT, which is why the record is not
encrypted with the code: an encrypted record would let anyone test guesses
against it.

`tests/codes.rs` runs the exchange against an eight-node DHT on the local
machine, and `tests/live_relay.rs` runs it through a relay with no direct
path between the hubs. On the public network, a code was created and
redeemed between two release builds in under two seconds each way. Codes
require internet access: a hub on loopback reports this, unless it is given
a DHT to use (`Hub::use_dht`, `TESSERA_DHT_BOOTSTRAP`).

### Linking a hub to a person

A pairing can be linked to a person (spec §9.3: "a pairing anchors naturally
to a contact"). The owner chooses which of the people named in their photos a
peer's hub belongs to, or none. A hub whose name matches someone ("Laura",
"Laura's laptop") prompts a question; the link is never assumed. The person's
page then lists their hubs.

This is face-layer data (Design Law 7). The person is referenced by their
`person_key`, so the link follows merges and points to no one if the person
is unnamed. It is shown and editable only while faces are enabled. It never
leaves this computer, so it does not require consent to share people. It is
never sent to that hub or any other and is never given to an agent (agent
sign-ins only reach `/mcp`). Unpairing removes it, and turning faces off
deletes it with the rest of the face data (migration **0035**,
`tests/peer_person_tests.rs`, `withdrawal_tests.rs`). `docs/faces.md`
describes what is stored, why, that it is not shared, and that it is
deleted.

## Shares

Access is denied by default. A **share** grants one peer a scope of photos,
with the three settings of §9.2:

| Setting | Values | Controls |
|---|---|---|
| Role | `view` · `contribute` · `admin` | Whether the peer can add photos (admin is reserved) |
| Content | `none` · `thumbnails` · `full` | Which image data is sent: none, previews or original files |
| Memory | `none` · `facts` · `rich` | Which metadata is sent: dates only; plus places; plus descriptions |

Two switches complement the settings:

- **Agents** controls whether the peer's AI agents may search the share
  (spec §8.7). It is off unless the owner enables it and can be changed at
  any time, since it controls who on the peer's side may ask, not what is
  shared. See [Peer agents](#peer-agents).
- **Location** applies to shares that include originals and controls
  whether originals keep their GPS data. It is off unless the owner enables
  it.

### Location in originals

A phone records the exact location in the file, to within a few meters,
while the memory setting reveals at most the town and region. Every original
that leaves the hub (fetched live, published to a relay or sent into another
library's share) therefore has its location removed first
(`tessera_index::location`, through `policy::original_to_send`):

- **In place.** GPS data in EXIF is cleared wherever it appears (JPEG and its
  embedded images, HEIC and AVIF items, TIFF-based RAW files, the CR3 GPS
  box, WebP, PNG with its checksum recomputed), and `GPS…` properties in XMP
  and the location of a motion photo's video are blanked. The file keeps its
  length and layout, and the pixels are not re-encoded.
- **Verified.** The result is read back, and if any location data remains,
  the original is not sent (a fetch is refused, or the file is left off the
  relay) and the reason is recorded. The owner's own file is never modified.
- **Kept on request.** If the owner enables location for a share, originals
  are sent unchanged. On the relay, those originals form a separate
  collection (a peer with a collection's keys can read all of it), and
  stripped and unstripped originals have different names, so changing the
  setting replaces the published files at the next publish. Files a peer
  already received remain theirs.
- **Spaces** have the same setting, applied to every member.
- A file with C2PA content credentials that also contains a location no
  longer verifies once the location is removed. Images created by Tessera
  never contain a location, so they are unaffected.

### Request policy

Every request is evaluated on the owner's hub, against the store, at the
time it is made (`policy.rs`, Design Law 5):

1. **Who.** An unpaired key may redeem an invite and nothing else.
2. **Which share.** Only the peer it was granted to, and only until it is
   revoked. A revoked share, another peer's share and a nonexistent share
   all receive the same answer, *no such share*, so a peer learns nothing
   about what else the hub holds.
3. **Which photos.** Those selected by the scope (see [Scope](#scope)),
   minus anything in a vault, anything marked sensitive and anything no
   longer in the library. There are two exceptions: a vault the scope names,
   while it is unlocked, and sensitive photos the owner explicitly selected
   for the share (spec §9.1, "unless explicitly added"). The share form shows
   the sensitive photos within the scope, blurred and excluded, and the
   owner can choose any of them to send through that share only. The choice
   is part of the scope (`Scope.sensitive`, included in the scope key, so the
   relay seals it separately), and only sensitive photos within the scope and
   outside any vault can be chosen. The owner can also override a photo's
   sensitivity from its detail screen. That is recorded as an undoable
   correction, and later passes do not mark the photo sensitive again.
   Excluded photos are not refused; they are absent: not listed, not
   counted, and not fetchable by hash (spec §9.5). Photos are identified
   between hubs by content hash, never by the owner's row ids.
4. **How much of each photo.** Determined by the settings. Face and person
   data is never sent at any level (Design Law 7), and nothing in the
   sharing path reads the face layer. Placeholder captions from a stand-in
   provider are never sent as descriptions.
5. **What the peer may add.** A contributing peer's photo is written to
   `received/peer-{id}/` (sealed and under an opaque name in an encrypted
   library; see `docs/security.md`), imported normally, added to the share's
   landing album and recorded as theirs. Files the owner already has are
   *not* added to the album, so the owner's own photo is not shared with
   every member just because someone uploaded the same file.

### Scope

A scope is **a set of included selections minus a set of excluded
selections** (`Scope` and `Selection` in `tessera-core`). A selection can
name an album, a place, a capture time range, a tag or a folder, and every
condition in a selection must match. Included selections are combined, and
any exclusion overrides every inclusion.

| Share | Scope |
|---|---|
| The Job 42 album | `+ album 42` |
| Belleville in May 2024 | `+ place Belleville, taken May 2024` |
| Job 42, and anything tagged *crew* | `+ album 42` `+ tag crew` |
| Missouri, except photos tagged *private* | `+ place Missouri` `− tag private` |
| The Paperwork vault, while it is unlocked | `+ vault Paperwork` |
| Photos of Mom | `+ person Mom` |
| Mom in 2024, including unconfirmed photos | `+ person Mom, taken 2024, unconfirmed` |
| Job 42, except the kids | `+ album 42` `− person Kit` `− person Sam` |

- **Places** match a town by name, or an area by name or as the suffix of a
  longer name: `Illinois` matches `St. Clair County, Illinois`. Matching is
  case-insensitive.
- **Dates** are capture times, with an inclusive start and exclusive end.
  Photos without a capture time match no date range.
- **Tags** include a photo only if it carries one of the owner's own tags,
  so a detector's guess cannot widen what is shared. For exclusion, any tag
  is enough, since excluding more is the safe direction.
- **Folders** are path prefixes compared as text: `/jobs/4` does not match
  `/jobs/42`, and `%` or `_` in a folder name have no special meaning.
- **Vaults** are included only by a selection that names them, only while
  they are unlocked, and only over live connections, never through a relay.
  See "Sharing a vault" in `docs/vaults.md`.
- **People** are described under [People](#people). Including a person
  includes only photos the owner confirmed, and excluding a person fails
  closed.

**Scopes can be edited in place** ("Change…" on the share). The same form is
shown, filled in with the current scope, and validated by the same rules as a
new share (`policy::edit`). Before saving, it shows what the peer would gain
and lose (`policy::change`, the preview's `change` field). Only the scope and
name change; the other settings have their own controls. Photos the peer
lost can no longer be fetched, live or from the relay, but anything already
received stays with the peer. On the relay the share moves to the collection
for its new scope (collections are keyed by scope), under that collection's
keys, and a collection no longer used by any share is removed
(`tests/edit.rs`). Member shares of a space follow the space.

Scopes are evaluated **when the peer makes a request**, not when the share is
granted. A photo that starts to match (a new Belleville photo, or a newly
added tag) is included from then on, and a photo that stops matching is
removed, for listing and fetching alike. The owner's preview says so: "*n*
photos now, and whatever else comes to match."

**The peer never sees the scope**, only the share's **name**: either the
owner's chosen name or one generated from what the scope includes (album
names, places, tags, the last component of a folder, a range of months). A
generated name never mentions exclusions or full paths, since exclusions
would reveal what is withheld and paths would reveal where files are stored.

### People

Selecting photos by who appears in them is the only condition that reads the
face layer (spec §9.2, Design Law 7). The face layer is read **on the owner's
hub when the scope is evaluated**, and none of it is sent: a peer receives
photos, never a face, bounding box, vector, person key or the owner's name for
anyone. A share that includes a person has only the name the owner gives it;
there is no generated name, because the peer sees the name. This is verified
on the wire at the highest memory and content settings
(`tessera-share/tests/people.rs`).

Face processing on the owner's computer needs no consent and is on unless the
owner turns it off (`tessera_core::faces_on`). Sending anything about people
**off the computer** requires the owner's consent to share people
(`docs/faces-consent.md`, `tessera_core::may_share_people`). It is requested
once, on the Faces screen or inline the first time a share or space includes
a person, and is kept until faces are turned off. Restarts and later wording
changes do not ask again. Until consent is given, creating a share or space
that includes a person, or adding a member to a person space, is refused.
Excluding a person is always allowed, since it only withholds photos.
Existing shares continue unchanged.

- **Only named people still known to the face layer.** A share references a
  person by a random **key**, never by cluster number, because cluster
  numbers are reused after faces are turned off and a share must never start
  pointing at someone else. A key is created when a cluster is first named
  and is kept through renames, unnaming and re-detection, as long as the
  person's faces exist.
- **Including a person includes only confirmed photos**, for the same reason
  as tags: a detector's match does not widen what is shared. The person's
  page shows each face filed under them, cropped from its photo so the right
  face in a group is the one being reviewed, with ✓ and ✗ buttons. ✗ ("not
  them") moves the face out of the person into its own cluster. "Yes, all
  *n* shown" confirms only the faces on screen. The share form shows how many
  more photos are **awaiting** confirmation; they are shared once confirmed,
  by the owner, not by the pass. Alternatively a share can be set to **"also
  send photos I haven't confirmed"**, an explicit choice by the owner. Its
  scope key differs, so the relay never seals one under the other's keys.
- **Excluding a person fails closed.** It excludes every photo matched to
  them, confirmed or not, **every photo the face pass has not processed
  yet** (so a new photo in the album is not shared before it has been
  checked), **and every photo with a detected but not yet clustered face**.
  The pass stores a batch's faces before clustering them, and until then a
  face belongs to no one, so without this rule the photo would be shared for
  those seconds. The form shows how many photos this withholds.
- **People survive a new detector.** A new face detector, or a decoder that
  reads photos differently, detects every face again, and the owner's work
  is carried over to faces found in the same positions: every name (and
  every key, and therefore every person-based share), every confirmation and
  every "not them". The face keeps its row, so its corrections can still be
  undone. Boxes are compared as fractions of the frame each detector
  processed, so a file read at a different size still matches. Clusters of
  unnamed people are recomputed. Shares do not change while re-detection
  runs: a face awaiting the new detector still counts as before, and a
  photo's earlier scan stays in effect until the new detector has processed
  it. A face the new detector does not find stays with its person, marked
  *earlier detector* on their page for the owner to keep or remove, so a
  share that excludes someone keeps excluding it. The exception is faces
  from a stand-in detector, which belong to no one: replacing a stand-in with
  a real detector starts from scratch (`tessera-store/src/carry.rs`,
  `tests/carry_tests.rs`).
- **Turning faces off removes people.** All keys are deleted. A share that
  included a person then contains none of their photos, and a share that
  excluded a person contains **nothing at all**, since nothing can determine
  who appears in what. Neither recovers when faces are turned on again,
  because the old keys are gone permanently, and the Sharing screen says so
  on each affected share. The Faces screen counts both kinds before faces are
  turned off.
- **Giving two clusters the same name prompts a question.** "Is this the
  same person?" offers a merge (faces and keys move, so a share of either
  includes both) or two people with the same name. The answer is never
  guessed, because either guess would misfile someone and shares follow the
  files. Merges, confirmations and "not them" are corrections and can be
  undone from the Corrections screen.
- **Cost.** At 50,000 photos, a single-person scope takes 6 ms to evaluate
  and "the whole library except one person" takes 85 ms
  (`perf_tests::person_scopes_at_50k`). The first version, using a per-photo
  `EXISTS`, took 23 s for each.

### Contributions

A share that accepts contributions needs a landing album, which must be an
album within the scope, or added photos would disappear from the share they
were added to. If the owner does not choose one, the first album in the
scope is used. A share without an album in its scope cannot accept
contributions, and granting one reports this.

`policy::grant` is the only way to create a share. It normalizes the scope
(trims values, lower-cases tags, removes trailing `/` from folders), rejects
a scope that selects nothing, checks that every named album exists, and sets
the landing album.

### Revocation and unpairing

Revocation takes effect on the next request. Anything the peer already
received stays with them; this is an inherent limit of sharing, not a bug,
and the spec says so. Unpairing revokes every share with the peer and
deletes its key, while its history is kept so the audit log still shows who
it was.

### Audit

Every request is logged per peer: what was requested, whether it was
answered, and what was returned or why not. Requests from unknown keys are
logged too, under the key that made them. The Sharing screen groups the log:
a series of fetches through one share is shown as one line summarizing what
was sent (`fetch ×7 · 6 previews, 1 original · 2.2 MB`) and expands to the
individual requests, and any other repeated request with the same answer is
shown as one line with a count.

## Peer agents

"Family can view my photos, but their agents can't scrape them" (spec §8.7)
is the default: a share is for the peer's people. When the owner enables
**agents** on a share, the peer's agents may *search* it, using the spec's
MCP-to-MCP passthrough: the agent asks its own hub, that hub asks this one
(`Ask` on the wire), and this hub's policy answers.

- **Only what the share carries.** A query is answered from exactly what the
  share's listing would give the peer: places only at `facts` or above, and
  descriptions only at `rich`. A query that needs more than the share
  carries is refused with an explanation, not answered with an empty list
  that would read as "no matches". Vaults, sensitivity and scope apply as
  everywhere else.
- **Live only.** Offline copies from the relay are for the peer's people to
  browse. Agent queries are answered only by this hub while it is running,
  so every query is checked against the owner's current rules. Nothing about
  the agents setting is published to the relay.
- **Every query is audited.** Each query is recorded under the peer with its
  text and result (`"red truck" in Belleville: 1 of 1 photos`), and the
  Sharing screen lists it under the peer's queries.
- **Images only when both settings allow it.** Agents search by content hash
  and the metadata the share carries. They may also *view* a photo (`Look`
  on the wire, `view_peer_photo` on the requesting side), but only when the
  share allows agents **and** includes images, and then only the preview,
  even if the share includes originals. Each view is recorded in the owner's
  audit log as `an agent looked at …`. No extra setting is needed: a share
  set to images and agents already allows both.

On the requesting side, three MCP tools reach out to peers:
`list_peer_shares` (queries every paired hub at once and returns the shares
open to agents, a count of shares open only to people, and which hubs did not
answer), `search_peer_share` (text, place, `YYYY-MM-DD` dates and a limit) and
`view_peer_photo` (one preview, by a hash returned from a search). They are
**off by default** in their own group on the Agents screen, because they send
an agent's text to another person's hub, where it is stored. The stdio binary
has no hub and reports this.

Three more tools in the same group, also off by default (Phase 5):

- **`get_peer_summary`**: a summary of a share (`Summary` on the wire) with
  the photo count, time span and photos per month, plus the ten most
  photographed places and five busiest days if the share carries facts. It
  is computed from exactly what the share's listing would return, so it
  reveals nothing a listing would not. It is refused like a search when
  agents are not allowed, and recorded as
  `an agent asked for a summary: N photos`.
- **`search_everywhere`**: the passthrough that is "transparent to the
  agent". One query runs against this library (through `search_photos` and
  its grant, so an agent without local search access gets no local results)
  and against every share open to agents, with results kept separate by
  owner. Results from different owners are never merged. A share that carries
  only dates cannot be searched by text and is listed as skipped.
- **`list_hubs`**: the directory of paired hubs, with names, pairing dates,
  what this library shares with each (name and settings, never the scope) and
  the spaces each belongs to. It reads only this library and sends nothing.
  Which person a hub belongs to is face-layer data, so it is only included
  for an agent that has the face tools while the owner has consented to
  sharing people.

The circles view (spec §10.3) shows the same directory to the owner: each
paired hub as a small square on the circle of the person it is linked to, and
a dotted line between hubs in the same space. Hubs not linked, linked to no
one, or linked to a person not shown in the circles are listed beside them.
It is built from this hub's data only; no other hub is queried, and no one's
people data crosses the network. A hub appears in the time scrubber from the
year it was paired.

The agents setting is enforced by the peer's hub and cannot be verified by
this one: a peer running modified software could pass whatever its user can
list to an agent anyway. What is guaranteed is that an unmodified hub never
does, and that every query this hub answers was allowed by its owner and is
recorded for review.

## Spaces

A space (spec §9.4) is a gallery shared by several peers: one of the owner's
albums, new or existing, with a share of it for each member. The owner
creates and owns it, and only the owner can add members, change roles or
close it. Each member has one of three roles, set per member and changeable
at any time:

| Role | Shown to the owner as | Permissions |
|---|---|---|
| `view` | a **share** | View |
| `contribute` | a **collaboration** | View, add photos, remove photos they added |
| `curate` | a **collaboration** | View, add photos, remove any photo |

- **One gallery.** The photos are in the owner's library. A member's
  additions are imported into the album like any contribution, so every
  member sees everyone's additions, subject to the owner's rules (vaults,
  sensitivity and settings apply as for any share).
- **Settings are per space.** Content, memory and the agents switch are set
  once for the space and apply to every member; enabling or disabling agents
  for the space applies to all of them. Only the role differs per member.
- **Removal is from the space only.** A `contribute` member can remove
  photos they added, and a `curate` member can remove any photo, including
  the owner's. Either way the photo is removed from the album, never from the
  owner's library. A photo the member cannot see cannot be removed, and
  receives the same *no such photo* answer as a fetch. Removal is `Remove` on
  the wire and is recorded under the member (`took f1c03512c6f7 out`).
  `curate` exists only for spaces; a plain share cannot grant it.
- **Removals wait while the owner is offline.** A removal requested while
  the owner's hub is offline is sealed to the owner, signed by the member and
  left in the owner's relay inbox alongside contributions (named `rm-…`, so
  the relay can tell them apart without reading either). When the owner's
  hub comes back online, it processes each removal in order using the rules
  as they are *then*, so a member demoted in the meantime is refused, and
  records it as `via the relay: …`. The member's hub keeps its own record of
  pending removals (migration 0027), so the photo, still in its copy from the
  relay, stays marked `leaving` across reloads. The record is resolved the
  next time the member views the space: a photo that is gone is done, and a
  photo still present while the owner is online is requested again live,
  with the owner's answer (identical either way) deciding it. A refusal is
  kept and shown ("Office kept a photo you asked to take out…") until the
  member has seen it.
- **Members see each other.** A member's view lists the other members, by the
  names their hubs paired under, with their roles, and each photo shows who
  added it: `mine` for their own, `by` with another member's name, and
  neither for the owner's. The owner's view shows the same for every photo. A
  contributor who is no longer paired is shown as *someone no longer paired*.
- **Closing a space ends it for everyone.** Every member's share is revoked
  in one transaction. The album and everything added to it stay in the
  owner's library and can be made into a space again. Removing a single
  member revokes their share.
- **One open space per album**, and only for albums whose photos are added
  manually. Smart album membership is defined by a rule, not by anyone
  adding to it.
- **Person spaces.** A space can be *of* a person the owner has named, such
  as a collection of Grandpa from everyone's photos or a parent's
  anniversary. Its gallery is then its album **plus** every photo the owner
  confirmed shows that person, following the rules under [People](#people):
  only confirmed photos are included, a photo confirmed later appears for
  every member at once, no face data is sent, and the person is referenced
  by key, so the space survives renames and re-detection and loses the
  person if faces are turned off (it then contains only its album). The space
  has whatever name the owner gives it, and a new one defaults to the
  person's name. Members' additions go into the album as usual. A photo
  included because it shows the person is in no album, so removing it is
  recorded against the space (`space_taken_out`, migration 0031) and removes
  it for every member. A contributor can still only remove their own
  additions, and adding the photo to the album again restores it. The person
  is fixed when the space is created, like its settings.

On the Sharing screen spaces have their own card for creating a space, adding
a paired peer with a role, changing roles, browsing and removing photos, and
closing the space. A peer's card shows which spaces they belong to. On the
member's side, a space is marked as such, with their role in the owner's
terms and the other members; each photo shows who added it, and **Remove**
appears under each photo the member may remove, including while offline.

## Stories

A space can be presented as a story (spec §10.5), either by its owner from
the library or by any member from what their share shows them. Both use the
same generator (`tessera-ai/src/story.rs`), so a member's story contains no
more than their own view of the gallery. There are three formats:

| Kind | Chapters | Each chapter shows |
|---|---|---|
| `event` | Split at pauses of 45 minutes | When, how many photos, by whom, where, and the most common subjects |
| `progress` | One per day, counted from the first ("Day 8") | The same, plus new places that day |
| `year` | One per month, its best 12 photos | The same, for all of the month's photos |

Within a chapter, photos taken within three minutes of each other form a
*moment*, and a moment captured by two or more people is marked with the
number of angles. All text comes from times, places, captions written by a
real model and who added each photo; placeholder captions are never quoted.
Undated photos are placed at the end of the story.

**Photo selection.** When photos have a quality score (the appearance pass's
aesthetic score, `0` to `1`), each month in a year story shows its best twelve,
but no more than two from any one day while other days still have photos, and
one per moment while other moments still have photos. A month with one great
afternoon and ten ordinary days therefore shows the afternoon's best frame and
every other day, not twelve frames from the afternoon. Each limit is relaxed
only when no remaining photo satisfies it. A chapter with more than one photo
uses its best as its **cover**, shown larger. The owner's story uses scores
from the library, and a member's uses the `score` field its share carries,
sent with places when the share's memory setting is *facts* or higher and
rounded to two decimals. When no photo is scored (the pass has not run, or the
share carries no facts), a month's twelve photos are spread evenly across it,
and there are no covers.

`GET /api/share/spaces/:id/story?kind=` (owner) and
`GET /api/share/peers/:id/remote/:share/story?kind=` (member) return the story
as JSON. The same paths ending in `story.html` return a single self-contained
web page with embedded images and styles, light or dark, that makes no
requests, named `<space> story.html`. The owner's story contains only what
members can see (nothing vaulted or sensitive). On the Sharing screen it is
**Story** on a space's card and **Tell its story** under a space the user is
a member of.

## No one in the middle

Tessera is decentralized by design: hubs do not need any server run by the
project or by a company to find each other, connect or share.

### Finding a hub

Lookup starts with what pairing exchanged. An invite contains every address
the hub knew for itself when it was created: local network addresses, any
public address its router opened for it (UPnP, NAT-PMP, PCP) or its relay
reported, and its relay's address. Each side stores the other's
(`Peer::addr_hint`), and a hub restarts on the same port (`hub.port` in the
library folder, `tessera_relay::bind_on`), so those addresses remain valid
across restarts as long as the network's own address does not change.

Beyond that, two lookup mechanisms are used, neither of which depends on
anyone's server (`iroh-mainline-address-lookup`,
`iroh-mdns-address-lookup`; `tessera_relay::bind`):

- **mDNS** advertises the hub's addresses to machines on the same local
  network.
- **The BitTorrent Mainline DHT**, with millions of nodes and no operator,
  holds a record signed with each hub's key. The record contains **only the
  hub's relay**, never the hub's own IP addresses. This is iroh's default and
  is kept deliberately: an IP address stored under a library's key in a
  public table would tell anyone with the key where the library is, and so
  roughly where its owner lives. Over the internet, a hub can therefore be
  found by its key alone only if it has a relay. A hub without one is reached
  at the addresses its peers stored, and when its network address changes, as
  home connections occasionally do, peers can reach it again once it sends a
  new invite or code.

### Connecting

Connections are direct where possible: hub to hub over QUIC, with the router
asked to open a port where it supports it (UPnP, NAT-PMP, PCP). For two hubs
behind routers to connect directly, each must know its public address, which
the hub's own relay reports (QUIC address discovery on UDP 7842 next to the
live port: `RelayConfig::discovery_port`, passed to hubs in `Request::Live` as
`LiveRelay`). The query uses the same pinned certificate as live connections,
so a hub only accepts its address from a relay it trusts, and the connection
is dropped before any answer if the relay is not trusted
(`tessera-relay/tests/discovery.rs`). The relay does not query itself.
Previously this address came from Number 0's relays; after they were removed
(#53), hubs behind routers had no way to learn it and connected through the
relay even when a direct connection was possible.

### Relays

**While one side is offline**, shares are stored, sealed, on a relay that an
owner runs (`tessera relay`, on any machine that stays on and is reachable),
or on a friend's relay, since a relay cannot read what it stores. See
[While one side is offline](#while-one-side-is-offline).

**Where routers block a direct path**, the same relay forwards the live
connection. `tessera relay` runs iroh's relay server next to its mailbox (TCP
3340 by default). A hub asks its relay for the live relay address
(`Request::Live`), checks that it can reach it, and sets it as its home relay
(`Hub::carry_through_relay`, on every relay cycle), so its address in every
invite and in the DHT says where it can be reached. Peers need no
configuration: every hub supports relays and connects through the one named
in a peer's address.

The connection to the relay uses TLS with a certificate the relay generates
itself (`tessera_relay::tls`), with no domain or certificate authority. Trust
comes from its fingerprint, which is only accepted through channels that are
already authenticated: the relay address the owner pastes
(`<key>#<fingerprint>`), answers signed by the relay's own key over the
mailbox, invites, and pairing, with each hub vouching only for its own relay.
Every hub checks relay certificates against fingerprints it was given itself
(`tls::Pins`, one table per endpoint) and refuses relays no one vouched for. A
relay with a certificate from a public CA, listed in `TESSERA_NAT_RELAYS`, is
verified normally. Inside the TLS connection, the traffic is still the two
hubs' own end-to-end QUIC.

An open relay forwards anyone's connections, with a per-connection limit. A
relay restricted to named owners (`--owners`) forwards connections for those
owners, the hubs they allow and, while an owner's invite is open, newcomers,
so that they can pair through it (`Request::Expect`; `tests/live_relay.rs`
runs with every endpoint reachable *only* through the relay). Other iroh
relays are only used when the owner lists them in `TESSERA_NAT_RELAYS`.
Tessera ships with none.

**Multiple relays.** The owner can configure more than one relay (separated
by `;`). Shares are published to each, with what each holds recorded per
relay (migration **0034**), so any of them can serve the shares. Peers receive
the full list at pairing and collect from the first that answers, and live
connections use every relay that forwards them, with iroh switching home
relays when one goes down. A relay that does not answer is treated as down for
30 seconds, so the others are tried without waiting on it
(`tests/fallback.rs`: with the first relay stopped and the owner offline, the
peer synced and opened an original from the second). The record of what a
relay holds was originally not tied to a specific relay, so changing the relay
address left the new relay without the photos the old one had; a newly added
relay now receives everything. There are no project-hosted relays, by design.

**Port forwarding for a relay at home.** On a machine with a public address,
the relay detects it and needs no setup. Behind a home router, the relay asks
the router to forward its live port by UPnP, NAT-PMP or PCP, using iroh's port
mapper (which already does this for iroh's UDP port), and advertises the
router's public address and external port. The mapping is renewed while the
relay runs and released when it stops (`tessera_relay::forward`; use
`--no-forward` to leave the router alone). If the router supports none of the
three protocols, or its address is not public (a second router or carrier
NAT), the relay reports this and the manual steps: forward TCP 3340 and start
the relay with `--host`. This has not yet been tested against a router that
supports these protocols, since the development network's router supports
none of them (`cargo run -p tessera-relay --example router` reports which
protocols a network's router supports, without forwarding anything).

### History

Until 2026-11-03, internet mode used iroh's `N0` preset: Number 0's DNS server
for finding hubs and Number 0's relay servers for crossing routers. They only
forwarded ciphertext, but they could see which hubs were online and who
connected to whom, and live sharing across routers depended on them. After the
change, a test with two release daemons and a release relay in internet mode
confirmed that the hubs paired and shared live, the owner reached the relay
knowing only its key, and neither daemon held any TCP connection (no relay
socket and no lookup request), only its QUIC sockets and mDNS.

## Wire protocol

ALPN `tessera/share/1`. Each request uses one bidirectional stream: a JSON
header and an optional raw byte body in each direction (`wire.rs`), so
original photos are never base64-encoded into JSON. Headers are limited to
16 MB and bodies to 256 MB, checked before any allocation.

## In the daemon

The daemon joins the network at startup as the library's hub, with its key in
the library database and received photos in `received/`. Peers see
it as `TESSERA_HUB_NAME`, or the machine's host name.
`TESSERA_NETWORK=loopback` keeps it on the local machine (no relays and no
lookups), for tests and for running two hubs on one machine. If the network
is unavailable at startup, the library starts without sharing; the sharing
endpoints return 503 with an explanation, and nothing else is affected.

The owner's endpoints are under `/api/share` (`share_api.rs`): invite, pair,
unpair, create a share with a scope and settings (`POST /api/share/shares`
takes `scope`, or `album` as shorthand for a single-album scope), preview a
scope before granting it (`POST /api/share/preview`: the photo count and the
name the peer would see), enable or disable agents on a share
(`PUT /api/share/shares/{id}/agents`), revoke a share and read a peer's audit
log. In the other direction they can list what a peer shares, browse it
(photos are streamed through the daemon and not stored) and send photos into
it. A refusal from the other hub is returned as a 403 with its explanation.
The **Sharing** screen covers all of this.

## While one side is offline

iroh connects two hubs only while both are running. So that a peer can browse
or contribute to a share while the owner's computer is off, the owner
publishes it to a **relay** (`crates/tessera-relay`), a small mailbox service
that anyone can run on an always-on machine (`tessera relay`, or the
`tessera-relay` binary). The owner sets its address on the Sharing screen or
in `TESSERA_RELAY`. Peers learn it at pairing and again each time they list
the owner's shares.

**The relay is trusted only for availability.** It holds queues, each owned
by the hub key that created it, and the owner specifies which other keys may
read from or write to each queue. The relay enforces this, but no hub relies
on it: everything is sealed before it reaches the relay (`seal.rs`), and the
relay only sees keys, sizes and timing, never a photo, place, album name or
content hash. The end-to-end test reads the relay's database and confirms that
none of these appear in it.

**What the owner publishes** (`relay.rs`, periodically and whenever a share
changes):

- A **manifest** per share, sealed to that peer only (ephemeral X25519 key
  agreement with the peer's hub key, XChaCha20-Poly1305) and signed inside by
  the owner. It contains exactly what a live listing would return, produced by
  the same `policy` code: vaulted, sensitive and missing photos are absent, and
  the memory setting determines the metadata for the rest.
- Each photo **once** per **collection**, where a collection is the photos of
  one scope, however many shares use it, keyed by the scope's canonical key.
  Photos are stored in the collection's queue, sealed under its **collection
  key** and named by a hash keyed with a secret only the owner holds, so the
  relay cannot test for a content hash it knows. A collection corresponds to a
  scope, never to an album: a peer given part of an album must not hold keys
  to the rest, so a narrower share of the same album is sealed again under its
  own keys. Previews and originals have **separate keys**, so a peer with
  previews only cannot open an original even if it fetches one.
- The collection keys, inside each manifest: the preview key for every peer
  whose share includes images, and the original key only for peers whose share
  includes originals.

**Key rotation.** When a peer loses a share, or is downgraded from originals
to previews, the collection starts a new **epoch** with new keys. The relay is
told to stop serving that peer, and anything added afterwards is sealed under
keys the peer never received. Peers that are still entitled receive every
epoch's keys. Anything the revoked peer already collected stays with it, as
with live shares.

**What the peer does** (`sync`): it collects its manifests into `mirror/` in
its own library, opens each with the pinned owner key (a manifest that fails
to open is ignored, so the relay can withhold content but not fabricate it),
and downloads the previews. Each photo's digest is in the signed manifest and
is checked on opening, so the relay cannot substitute one photo for another,
and a manifest older than the one already held is rejected, so the relay
cannot roll a share back. A withdrawn share is removed from the mirror on the
next sync. Originals are downloaded when opened.

If the owner's hub does not answer within six seconds, the daemon answers from
the mirror and says so (`offline: true`, with the collection time), and does
not contact that hub again for 30 seconds, so a grid of previews does not wait
six seconds per photo.

**Contributions** go to the owner's **inbox** queue, which contributing peers
can write to but not read. Each is sealed to the owner and signed by the
sender, and the relay's record of the sender is checked against that
signature. The owner imports them at the start of its next publish cycle under
the same rules as a live contribution (the share must still be active and
still allow contributions), and the audit log records them as *via the
relay*. A contribution made while the owner is offline therefore does not
wait on the owner's import.

**Audit.** Publishing a manifest is recorded under the peer it was published
for (`relay` in the log): it was not requested, but it records what was sent
where.

A live contribution is answered only after it has been imported, so the
sender can be told it arrived. Measured between two release daemons on
loopback with 2.5 MB field photos: 0.38 to 0.44 s per photo, including
transfer, import and preview. Answering before import would save a fraction of
that and leave the sender uncertain. A contribution made while the owner is
offline is queued in the inbox instead.

## Keeping a share offline

A peer downloads previews of every share at each sync, and an original is
fetched from the relay when opened and then kept. A share that includes
originals can also be **kept locally** ("keep its originals on this computer",
under what the peer shares with you). Its originals are then downloaded in
advance at every sync, so the whole share opens with both the owner and the
relay unavailable (spec §9.2, "cached or stream-only"). The setting is stored
in the mirror next to the share's manifest. When it is turned off, originals
kept only because of it are deleted and previews stay; a withdrawn share
removes its setting too. The screen shows how many originals are stored and
their total size, and refreshes while the rest are downloading
(`Mirror::{keep_originals, kept}`,
`PUT /api/share/peers/:id/remote/:share/offline`; `tests/edit.rs`). Tested
with two release daemons and a release relay: after enabling it from the
screen and stopping both the owner and the relay, both originals opened
unchanged.

## Limitations

- **Hubs behind two closed routers.** A hub without a relay, and its peers,
  cannot connect across two routers that block direct connections. This is
  the cost of having no server in the middle.
- **Rotation does not re-seal existing data.** Photos sealed under an old
  epoch stay under it, so a revoked peer that kept those keys and colludes
  with the relay could read photos it already had access to.
- **Faces are carried over by position only.** During re-detection a face is
  matched by its position in the photo. If a file is decoded with a different
  rotation than before (for example, a decoder that starts honoring an
  orientation it previously ignored), nothing matches, and its faces stay
  marked *earlier* with their people, with boxes in the old frame.
- **Counting large scopes takes time.** About 0.1 s for a 50,000-photo share,
  including the owner's "more while unlocked" count (`tests/perf.rs`). The
  Sharing screen counts each live share, so a dozen whole-library shares take
  about a second to open.
- **Agents see previews, not originals.** A view returns one preview at a
  time, live. An agent cannot fetch originals, or view anything from an
  offline copy.
- **Spaces belong to one owner.** A space lives on the hub that created it.
  While that hub is offline, members read it from the relay like any share,
  and their additions and removals wait in its inbox. A photo one member added
  and another removed stays in the owner's library under `received/`, for the
  owner to keep or delete. A space's settings are fixed when it is created.
- **Stories are based on metadata, not image content.** The best photos are
  chosen by appearance score (sharpness, exposure, color), not by who is in
  them or what they show. A person space tells that person's story from
  everyone's photos, but a story never names anyone else in a photo; names
  stay on the owner's side.
- **A hub whose address changes needs a new invite.** A restarted hub uses the
  same port, so its peers' stored address still works; in internet mode mDNS
  finds it on the local network, and the DHT finds it through its relay if it
  has one. It cannot be found if its address changed and none of these apply:
  a home connection with a new address and no relay, a hub whose port was
  taken while it was off, or anything in `TESSERA_NETWORK=loopback`, which has
  no lookups. Peers cannot reach it until it sends a new invite. Redeeming an
  invite from an already paired hub is accepted and updates the address on
  both sides immediately, without waiting for the failed-connection cooldown
  to expire.
- **Duplicate contributions reveal ownership.** If a peer uploads a file the
  owner has but has not shared, the photo does not appear in the album, which
  tells the peer the owner has it. The sender already had the file, so this is
  documented rather than fixed.
