# Sharing between hubs

Phase 4, spec §9.2–§9.3. **iroh is the pipe; the owner's grants are what is
allowed through it.** The code is `crates/tessera-share`.

## Who is who

A hub is a key. `hub.key` in the data directory is an Ed25519 secret, made
on first start and written owner-read-only; its public half is the hub's
identity to every peer, and iroh authenticates every connection by it in the
handshake. Nothing above the transport ever takes a peer's word for who it
is — the key that connected is the key that asked.

**Pairing, not accounts.** The owner makes an invite: an upper-case base32
string (QR-friendly, survives being read aloud) carrying this hub's key,
where it can be reached, and a 16-byte secret. It travels out of band. The
first hub to redeem it is pinned as a peer, and pins this one back. The
secret works once and for ten minutes, and this hub keeps only its BLAKE3
hash — a copy of the database cannot be used to pair. A used, expired and
invented invite all get the same answer.

The same invite goes three ways, and whichever is used first spends it:

- **As text**, pasted.
- **As a QR code**, drawn by the hub (`POST /api/share/qr`, an SVG) and read
  by the other hub from its camera — frames twice a second — or from a
  picture of the screen (`POST /api/share/qr/read`, decoded with `rqrr`,
  pictures capped at 4096 px a side). Both are done on the machine itself;
  no picture leaves it.
- **As four words read aloud** — `top tiny clinic proof` (`code.rs`, spec
  §9.3's "short-lived pairing string"). The words are BIP 39's: 2,048, each
  told apart by its first four letters, which is all anyone has to type.
  The first two say where to look: the inviting hub leaves where it is in
  the BitTorrent Mainline DHT under a key made from them (BEP 44, the same
  DHT hubs publish their relays in — no server of anyone's). The four together are a
  SPAKE2 password: the hubs agree on a key only if both used the same words,
  and the inviting hub hands over the invite sealed under it; the invite is
  then redeemed as if pasted. A hub reachable through a relay leaves only
  the relay and the fingerprint of the certificate it serves — no IP
  address of its own — and the other hub, which has nothing yet vouching
  for that relay, trusts the fingerprint only for the code's one exchange,
  made from an endpoint and key of its own that publish nothing; the hub
  itself trusts the relay only once the invite the words open vouches for
  it. A hub with no relay has nothing else to give: its record carries its
  IP addresses, as many as fit, and is the one place Tessera puts a hub's
  own addresses in the DHT. Either way the record is written over with
  nothing as soon as the code is used, runs out of tries or runs out of
  time. A code given just before the hub stops is not taken back; the
  DHT's nodes drop it on their own (BEP 44 lets them after two hours).
  Someone who learns the first two words can read the record, or write
  over it, but cannot test guesses at the rest on their own: each try is a
  round with the inviting hub, which allows three per code and writes each
  in its audit. The DHT's nodes see only the first two words'
  key; the password is never put in the DHT at all, which is why the record
  is not sealed with the code — a seal would be the very test of a guess.
  `tests/codes.rs` runs it against a DHT of eight nodes on this machine,
  and `tests/live_relay.rs` through a relay with no direct path at all; on
  the real network a code was made and redeemed between two release hubs in
  under two seconds each way. Codes need the internet: a hub on loopback
  says so, unless given a DHT to use (`Hub::use_dht`,
  `TESSERA_DHT_BOOTSTRAP`).

**Whose hub it is.** A pairing anchors to a person (spec §9.3: "a pairing
anchors naturally to a contact"): the owner says which of the people named
in their photos a peer's hub is, or that it is none of them. A hub whose
name is someone's — "Laura", "Laura's laptop" — is asked about, never
assumed. The person page then lists their hubs. This is face-layer data
(Design Law 7): the person is named by their `person_key`, so the anchor
follows a merge and names no one once they are unnamed; it is shown and
settable only while faces are on — it never leaves this computer, so it
needs no agreement to share people; it is never
sent to that hub or any other and never told to an agent (agents' sign-ins
reach `/mcp` only); unpairing forgets it, and turning faces off deletes it
with the rest (migration **0035**, `tests/peer_person_tests.rs`,
`withdrawal_tests.rs`). `docs/faces.md` names it — what is kept, why, that
it does not travel, and that it is deleted.

## What a peer can have

Default deny. A **share** grants a scope of photos to one peer with the
three dials of §9.2:

| Dial | Values | What it decides |
|---|---|---|
| Role | `view` · `contribute` · `admin` | whether the peer can add photos (admin is reserved) |
| Content | `none` · `thumbnails` · `full` | which pixels: none, previews, or the original bytes |
| Memory | `none` · `facts` · `rich` | what the library knows: dates only; + places; + descriptions |

And a fourth switch, beside the dials: **agents** — whether the peer's AI
agents may search the share (spec §8.7). Off for every share unless the
owner turns it on, and it can be turned on or off in place, since it decides
who on their side may ask, not what is shared. See "Their agents", below.

And a fifth, for a share that carries originals: **location** — whether the
originals keep where they were taken. Off unless the owner ticks it. A phone
writes the exact spot into the file, to a few metres; the memory dial tells
a peer at most the town and region. So every original that leaves — fetched
live, put on the relay, or sent into someone else's share — has its
location removed first (`tessera_index::location`, through
`policy::original_to_send`):

- **In place.** GPS in EXIF is emptied wherever it sits (a JPEG and the
  further images it carries, HEIC/AVIF items, TIFF-based RAWs, a CR3's GPS
  box, WebP, PNG with its checksum redone); `GPS…` properties in XMP and a
  motion photo's movie location are blanked. The file keeps its length and
  layout: the pixels are the original's, nothing is re-encoded.
- **Checked.** The result is read again; if anything still says where, the
  original is not sent — refused when fetched, left off the relay — with
  the reason. The owner's own file is never touched.
- **Kept, when the owner says.** Then the original goes as it is. On the
  relay those originals are a collection of their own (a peer holding a
  collection's keys can read all of it), and stripped originals are named
  apart from kept ones, so switching replaces what is there at the next
  publish. What a peer already took away is theirs.
- **Spaces** have the switch too, for every member at once.
- A file signed with C2PA content credentials that also carries a location
  stops verifying once the location is removed; Tessera's own pictures
  carry no location in the file, so theirs are untouched.

Every request is decided on the owner's hub, against the store, at the time
it is asked (`policy.rs`, Design Law 5):

1. **Who.** A key nobody paired with may redeem an invite and nothing else.
2. **Which share.** Only the peer it was granted to, only until it is
   revoked. Revoked, someone else's and never-existed are one answer — *no
   such share* — so a peer learns nothing about what else the hub holds.
3. **Which photos.** What the scope selects (below), less anything in a
   vault, anything tiered sensitive, and anything no longer in the library
   — no scope reaches past that, except into a vault it names, while that
   vault is unlocked, and a sensitive photo the owner chose for it (spec
   §9.1, "unless explicitly added"): the share form shows the sensitive
   photos the scope takes in, blurred and held back, and the owner picks
   any to send — that photo, through that share alone. The choice is part
   of the scope (`Scope.sensitive`, in its key, so a relay seals it apart),
   and only a sensitive photo the scope takes in, outside any vault, can be
   chosen. The tier itself is the owner's to override on the photo's
   screen; their word is a correction, undoable, and no later pass marks
   sensitive what they said is not. Those held back are not refused; they are absent —
   not listed, not counted, and not fetchable by hash (spec §9.5). Photos
   are named between hubs by content hash, never by the owner's row ids.
4. **How much of each.** By the dials. Face and person data is never sent at
   any level (Design Law 7); nothing in the sharing path reads the face layer.
   A stand-in's placeholder caption is never sent as a description.
5. **What they may add.** A contributing peer's photo is written under
   `received/peer-{id}/` — sealed, under a name that says nothing, in an
   encrypted library (`docs/security.md`) — imported like any other, added to the share's
   landing album and recorded as theirs. Bytes the owner already holds are
   *not* pulled into the album: a photo of the owner's own does not start
   travelling to every member of a share because someone uploaded the same
   file.

### Scope

A scope is **selections taken in, less selections left out** (`Scope`,
`Selection` in `tessera-core`). A selection names any of: an album, a place,
a span of capture time, a tag, a folder — and every condition it names must
hold. Selections add up; any exclusion wins over every inclusion.

| Share | Scope |
|---|---|
| The Job 42 album | `+ album 42` |
| Belleville in May 2024 | `+ place Belleville, taken May 2024` |
| Job 42, and anything tagged *crew* | `+ album 42` `+ tag crew` |
| Missouri, but not what is tagged *private* | `+ place Missouri` `− tag private` |
| The Paperwork vault, while it is unlocked | `+ vault Paperwork` |
| Photos of Mom | `+ person Mom` |
| Mom in 2024, and the ones not yet confirmed | `+ person Mom, taken 2024, unconfirmed` |
| Job 42, but not the kids | `+ album 42` `− person Kit` `− person Sam` |

- **A place** matches a town by name, or an area by name or as the end of a
  longer one: `Illinois` takes in `St. Clair County, Illinois`. Case does
  not matter.
- **Dates** are capture time, from inclusive, to exclusive. A photo with no
  capture time is in no date range.
- **A tag** takes a photo *in* only if it is one of the owner's own tags. A
  detector's guess does not widen what leaves the hub. To leave a photo
  *out*, any tag is enough: excluding more is the safe direction.
- **A folder** is a path prefix compared as text: `/jobs/4` does not take in
  `/jobs/42`, and `%` or `_` in a folder name mean nothing special.
- **A vault** is reached only by a selection that names it, only while it is
  unlocked, and only live — never through a relay. See `docs/vaults.md`,
  "Sharing a vault".
- **A person** — see *People*, below. Taking someone in takes only photos
  the owner confirmed show them; leaving someone out fails closed.

**A scope can be changed in place** ("Change…" on the share): the same
form, filled in with what it holds, checked by the same rules as a new
share (`policy::edit`), and before anything is saved it says what the peer
would gain and lose (`policy::change`, the preview's `change`). Only the
scope and the name change; the dials keep their own controls. What the
peer lost it can no longer fetch, live or from the relay; what it already
received stays with it. On the relay the share moves to the collection of
what it holds now — a collection is filed by scope — under that
collection's keys, and one no share holds any more is taken back
(`tests/edit.rs`). A space's member shares follow their space.

A scope is decided **when the peer asks**, not when the share is granted. A
photo that comes to match (a new Belleville photo, a tag added) is in the
share from then on, and one that stops matching is gone from it, list and
fetch alike. The owner's preview says so: "*n* photos now, and whatever else
comes to match."

**The peer never sees the scope.** It sees the share's **name**: the owner's
words, or one made up from what the scope takes in (album names, places,
tags, a folder's last part, a span of months). The made-up name never
mentions what is left out, and never a whole path. Exclusions would say what
is being kept back, and folders where things live.

### People

Choosing photos by who is in them is the one condition read from the face
layer (spec §9.2, Design Law 7). The face layer is read **inside the owner's
hub, when the scope is evaluated**, and nothing from it travels: a peer gets
photos, never a face, a box, a vector, a person's key, or the owner's name
for anyone. A share that takes someone in is called only what the owner
writes for it — there is no default name, because a peer sees the name.
Checked on the wire at the richest memory and fullest content there is
(`tessera-share/tests/people.rs`).

Faces on the owner's own computer ask nothing: they are on unless the
owner turns them off (`tessera_core::faces_on`). What **leaves** it waits
for the owner's agreement to share people (`docs/faces-consent.md`,
`tessera_core::may_share_people`), asked once — on the Faces screen, or
inline the first time a share or space takes someone in — and kept until
faces are turned off; a restart or a later edit to the wording never asks
again. Until it is given, a new share or space that takes someone in, or a
new member of a space of someone, is refused. Leaving someone out is always
allowed: it only holds photos back. Shares already made go on as they are.

- **Only someone the owner named**, and only someone the face layer still
  knows. A share names a person by a random **key**, never a cluster
  number: cluster numbers are handed out again after faces are turned off,
  and a share must never come to point at someone else. A key is made when
  a cluster is first named and kept through renames, un-naming and
  re-detection, for as long as its faces exist.
- **Taking a person in takes only photos the owner confirmed** — the rule
  tags follow, for the same reason: a detector's match does not widen what
  leaves the hub. The person's page shows each face the library filed under
  them, cut out of its photo so the right face in a crowd is the one being
  judged, with ✓ and ✗. ✗ ("not them") takes the face out of the person
  into a cluster of its own. "Yes, all *n* shown" confirms only what is on
  the screen. The share form says how many more photos **wait** for
  confirmation, and they go once confirmed — the owner's act, not the
  pass's. A share may instead say **"also send photos I haven't
  confirmed"**, the owner's explicit choice; its scope key differs, so a
  relay never seals one under the other's keys.
- **Leaving a person out fails closed.** It leaves out any photo the
  library matched to them, confirmed or not, **every photo the face pass
  has not looked at yet** — a new photo in the album does not leave before
  it has been checked — **and every photo with a face found but not yet
  grouped**: the pass stores a batch's faces before it groups them, and
  until then a face of theirs belongs to nobody, so for those seconds the
  photo would have gone. The form says how many photos that holds back.
- **A new detector keeps the people.** A new face detector, or a decoder
  that reads the photos differently, finds every face again — and what the
  owner made of the faces is carried onto the faces found in the same
  places: everyone named (and every key, so every share by person), every
  confirmation, every "not them". The face keeps its row, so its
  corrections still undo. Boxes are compared as fractions of the frame each
  detector looked at, so a file read at another size still matches. The
  detector's own groupings of people nobody named are redone. Shares do not
  move while it runs: a face waiting for the new detector still counts as
  what it was, and a photo's earlier scan stands until the new one has
  looked. A face the new detector does not find stays with its person,
  marked *earlier detector* on their page for the owner to keep or take out
  — so a share that leaves someone out goes on leaving it out. The one
  exception is a stand-in detector's faces, which are nobody's: replacing a
  stand-in with a real detector starts clean (`tessera-store/src/carry.rs`,
  `tests/carry_tests.rs`).
- **When the faces go, the people go.** Turning faces off deletes every
  key. A share that took someone in then holds none of their photos; one
  that left someone out holds **nothing at all**, because nothing can say
  who is in what. Neither comes back by itself when faces are turned on
  again — the old keys are gone for good — and the Sharing screen says so
  on each share. The Faces screen counts both kinds before the owner turns
  faces off.
- **Naming two clusters alike asks.** "Is this the same person?" — merge
  (faces and keys move, so a share of either holds both) or two people of
  one name. Never guessed: either guess files someone wrongly, and a share
  follows the files. Merges, confirmations and "not them" are corrections,
  undone from the Corrections screen by putting the faces back.
- **Cost.** At 50,000 photos, a person's share takes 6 ms to evaluate and
  "the library, less one person" 85 ms (`perf_tests::person_scopes_at_50k`).
  Written first as a per-photo `EXISTS`, the same queries took 23 s each.

**Contributions land in an album.** A share that takes contributions needs
one, and it must be an album the scope takes in, or what a peer adds would
vanish from the share it was added to. When the owner does not say which,
it is the first album the scope takes in. A share with no album in its
scope cannot take contributions, and granting one says so.

`policy::grant` is the one way a share is made: it tidies the scope (trims,
lower-cases tags, drops a folder's trailing `/`), refuses one that takes
nothing in, checks every album it names exists, and settles the landing.

**Revocation** takes effect on the next request. What the peer already
received stays with them — that is cryptographic reality, not a bug, and the
spec says so. Unpairing revokes every share with the peer and forgets its
key; its history stays, so the audit still says who.

**Audit.** Every request is logged per peer — what was asked, whether it was
answered, what was returned or why not. A stranger's knock is logged too,
under the key that knocked.

## Their agents

"Family can view my photos, but their agents can't scrape them" (spec §8.7)
is the default: a share is for the peer's people. When the owner ticks
**agents** on a share, the peer's agents may *search* it — and the path is
the spec's MCP-to-MCP passthrough: their agent asks their hub, their hub
asks this one (`Ask` on the wire), and this hub's policy answers.

- **Only what the share carries.** A question is answered from exactly what
  the share's list would give the peer: places only at `facts` or above,
  descriptions only at `rich`. A question that needs more than the share
  carries is refused in words, not answered with an empty list that would
  read as "none of these". Vaults, sensitivity and the scope apply as they
  do to everything else.
- **Live only.** A share kept from the relay is for its person to look
  through; agents are answered by this hub, while it is running, so that
  every question meets the owner's current rules. Nothing about the switch
  is on the relay.
- **What was asked is in the audit.** Each question is recorded under the
  peer with its words and its answer — `"red truck" in Belleville: 1 of 1
  photos` — and the Sharing screen shows it under what they have asked.
- **Pictures only when both switches agree.** An agent searches by
  content hash and the facts the share carries. It may also *look* at a
  photo (`Look` on the wire, `view_peer_photo` on the asking side) — but
  only when the share lets agents in **and** carries pictures, the two
  dials the owner already turns, and then only the preview, even on a
  share that carries originals. Each look is in the owner's audit as
  `an agent looked at …`. Nothing new to switch on: a share the owner set
  to "pictures, and agents" was already saying yes to both.

On the asking side, three MCP tools reach out: `list_peer_shares` (every
paired hub, asked at once; shares open to agents, plus a count of those
shared only with people, and which hubs did not answer),
`search_peer_share` (text, place, `YYYY-MM-DD` days, a limit), and
`view_peer_photo` (one preview, by the hash a search returned). They are
**off by default here too**, in their own group on the Agents screen: they
send words an agent chose to someone else's hub, where they are kept. The
stdio binary has no hub and says so.

Three more, in the same group and off by default the same way (Phase 5):

- **`get_peer_summary`** — a share in sum (`Summary` on the wire): how many
  photos, their span and photos a month; and, when the share carries facts,
  the ten places most photographed and the five busiest days. Counted from
  exactly what the share's list would hand the peer, so it says nothing a
  list would not — only in fewer words. Refused like a search when agents
  are not let in, and recorded as `an agent asked for a summary: N photos`.
- **`search_everywhere`** — the passthrough "transparent to the agent":
  one query asked of this library (through `search_photos` and its grant,
  so an agent kept out of local search gets nothing local here) and of
  every share open to agents, answers kept apart by whose they are. Nothing
  is merged across owners. A share carrying only times cannot be searched
  by words and is listed as skipped, not asked.
- **`list_hubs`** — the directory of paired hubs: names, when they paired,
  what this library shares with each (name and dials, never the scope) and
  the spaces each is in. Read from this library alone; nothing is sent.
  Whose each hub is is face-layer knowledge, so it is told only to an agent
  that holds the face tools while the owner has agreed to share people.

The circles (spec §10.3) show the same directory to the owner: each paired
hub as a small square on the circle of the person it was anchored to, and
a dotted line between hubs in the same space. A hub not anchored, anchored
to no one, or whose person is not among the circles is listed beside them.
It is drawn from what this hub knows — no other hub is asked, and no one's
people cross the wire. A hub appears in the time scrubber from the year it
paired.

The switch is honoured by the peer's hub, not proven to this one: a peer
running modified software could feed what its person can list to an agent
anyway. What it does guarantee is that an honest hub never does, and that
every question this hub answers is one its owner allowed and can read back.

## Spaces

A space (spec §9.4) is one gallery several peers share: one of the owner's
albums — new, or one they already have — and a share of it to each member.
The owner made it and owns it; nobody else can add members, change roles or
close it. Each member has one of three roles, set per member and changed in
place:

| Role | The owner calls it | May |
|---|---|---|
| `view` | a **share** | look |
| `contribute` | a **collaboration** | look, add photos, take out what they added |
| `curate` | a **collaboration** | look, add photos, take any photo out |

- **One gallery.** The photos live in the owner's library. What a member
  adds is imported into the album like any contribution, so every member
  sees what every other added, by the owner's rules — vaults, sensitivity
  and the dials apply as they do to every share.
- **The dials are the space's.** Pictures, memory and the agents switch are
  set once for the space and are the same for every member; turning agents
  on or off for the space does it for all of them. What differs is the role.
- **Taking out is out of the space.** A `contribute` member removes photos
  they added; a `curate` member any photo — the owner's own too. Either way
  out of the album, never out of the owner's library. A photo they could
  not see is not one they can remove: the same *no such photo* as a fetch.
  Removing is `Remove` on the wire, recorded under the member: `took
  f1c03512c6f7 out`. `curate` is a space's alone; a plain share cannot
  grant it.
- **A removal waits for an owner who is away.** Asked while the owner's
  hub is offline, it is sealed to the owner, signed by the member, and left
  in the owner's relay inbox beside contributions (named `rm-…`, so the
  relay can tell them apart and still read neither). When the owner's hub
  is next online it decides each, in the order they were left, by the rules
  as they are *then* — a member demoted meanwhile is refused — and audits
  it `via the relay: …`. The member's hub keeps its own note of what it
  asked (migration 0027), so the photo — still in its copy from the relay —
  is marked `leaving` however often the screen is reloaded. The note is
  settled the next time the member looks: a photo no longer there is done;
  one still there, with the owner online, is asked out again live, and the
  owner's answer — the same either way — decides it. A refusal is kept and
  said ("Office kept a photo you asked to take out…") until the member
  reads it.
- **Members see each other.** A member's view of the space names the other
  members, by the names their hubs paired under, with each one's role; and
  each photo says who added it — `mine` for their own, `by` with another
  member's name, and neither for the owner's. The owner's card says the
  same of every photo. A contributor no longer paired shows as *someone no
  longer paired*.
- **Closing ends it for everyone.** Every member's share is revoked in one
  transaction; the album and everything added to it stay in the owner's
  library, and can be made a space again. Removing one member is revoking
  their share.
- **One open space per album**, and only an album photos are put in by
  hand — a smart album's members are decided by its rule, not by anyone
  adding to it.
- **A space of someone.** A space may be *of* a person the owner named —
  a reel of Grandpa from everyone's photos, a parent's anniversary. Its
  gallery is then its album **and** every photo the owner has confirmed
  shows them, by the rules of *People* above: only confirmed photos, one
  confirmed later joins for every member at once, nothing of the face
  layer travels, and the person is named by their key, so the space keeps
  them through renames and re-detection and loses them when faces are
  turned off (it then holds its album). The space is called whatever the
  owner names it; a new one defaults to the person's name. What members add
  lands in the album as ever. A photo there because it shows the person is
  in no album, so taking it out is noted against the space
  (`space_taken_out`, migration 0031) and leaves it for every member — a
  contributor still only takes out what they added; putting it into the
  album again brings it back. The person is fixed when the space is made,
  like its dials.

On the Sharing screen spaces have their own card: make one, add a paired
peer with a role, change a role, look through the photos and take one out,
close it. A member's peer card says which spaces they are in; on the
member's side a space is marked as one, with their role in the owner's
words and who else is in it, each photo says who added it, and **Remove**
shows under each photo the member may take out — offline too.

## Stories

A space can be told as one story (spec §10.5) — by its owner, from the
library, and by any member, from what their share shows them; the same
generator (`tessera-ai/src/story.rs`) either way, so a member's story says
no more than their own gallery does. Three ways of telling:

| Kind | Chapters | Says of each |
|---|---|---|
| `event` | by its pauses (45 min) | when, how many, whose, where, what was seen most |
| `progress` | one per day, counted from the first ("Day 8") | the same, and where was new that day |
| `year` | one per month, its best 12 | the same, of all the month's photos |

Inside a chapter, photos within three minutes are one *moment*; a moment
two or more people caught is marked with how many angles — what a merged
album has that nobody's own does. Every word comes from times, places,
captions a real model wrote and who added each photo; a stand-in's caption
is never quoted. Undated photos close the story.

**The best, not the most.** Where the photos carry a quality score — the
appearance pass's aesthetic score, `0`–`1` — a year's month shows its best
dozen, but no more than two from any one day while other days have photos
left, and one a moment while other moments do: a month with one great
afternoon and ten ordinary days shows the afternoon's best frame and every
day, not twelve frames of the afternoon. Each limit gives way only once
nothing left meets it. A chapter of more than one photo names its best
as its **cover**, shown larger. The owner's story scores from the
library; a member's from the `score` its share carries, sent with the places when
the share's memory is *facts* or more, rounded to two places. Where no
photo is scored — the pass has not run, or the share carries no facts —
a month's dozen is spread evenly over it, and there are no covers.

`GET /api/share/spaces/:id/story?kind=` (owner) and
`GET /api/share/peers/:id/remote/:share/story?kind=` (member) answer the
story as JSON; the same paths ending `story.html` answer it as one web page
to save — pictures inside it as data, styles inside it, light or dark, no
request to anywhere — named `<space> story.html`. The owner's tells only
what members see (nothing vaulted or sensitive). On the Sharing screen it is
**Story** on a space's card and **Tell its story** under a space one is in.

## No one in the middle

Tessera is decentralized by design: no server of the project's, and none of
a company's, is needed for hubs to find each other, connect, or share.

- **Finding a hub** starts with what pairing handed over. An invite carries
  every address the hub had for itself when it made it: on the local
  network, any public one its router opened for it (UPnP, NAT-PMP, PCP) or
  its relay told it, and its relay's. Each side keeps the other's
  (`Peer::addr_hint`), and a hub comes back on the port it had (`hub.port`
  in the library's folder, `tessera_relay::bind_on`), so those addresses
  stay good across restarts for as long as the network's own address does.
  Beyond that, two lookups, neither of them anyone's server
  (`iroh-mainline-address-lookup`, `iroh-mdns-address-lookup`;
  `tessera_relay::bind`):
  - **mDNS** gives the hub's addresses to machines on the same local
    network.
  - **The BitTorrent Mainline DHT** — millions of nodes, run by no one —
    holds a record each hub signs with its key. The record names **only the
    hub's relay**, never the hub's own IP addresses. That is iroh's default,
    kept on purpose: an IP address filed under a library's key in a public
    table would tell anyone who has the key where the library is, and so
    roughly where its owner lives. So across the internet a hub is found by
    its key alone only when it has a relay (below). A hub without one is
    reached at the addresses its peers kept; when its network's address
    changes, as a home connection's does now and then, its peers reach it
    again once it sends a fresh invite or code.
- **Connecting** is direct where it can be: hub to hub over QUIC, the
  router asked to open a port where it will (UPnP, NAT-PMP, PCP). For two
  hubs behind routers to meet directly, each must know the address the
  internet sees it at; the hub's own relay tells it (QUIC address
  discovery, UDP 7842 beside the live port: `RelayConfig::discovery_port`,
  passed to hubs in `Request::Live` as `LiveRelay`). It is asked over the
  same pinned certificate as live connections, so a hub takes its address
  only from a relay it trusts: one that does not trust it breaks off before
  an answer comes (`tessera-relay/tests/discovery.rs`). The relay does not
  ask itself. Before this, the address came from Number 0's relays; when
  those were dropped (#53) hubs behind routers had no way to learn it, and
  met through the relay where they could have met directly.
- **While one side is off**, shares wait, sealed, on a relay an owner runs
  themselves (`tessera relay`, on any machine that stays on and can be
  reached) — or a friend's: a relay reads nothing it keeps.
- **Where routers block a direct path**, the same relay carries the live
  connection. `tessera relay` runs iroh's relay server beside its mailbox
  (TCP 3340 by default); a hub asks its relay where (`Request::Live`),
  checks it can reach that, and makes it its home relay
  (`Hub::carry_through_relay`, every relay turn) — so its address, in
  every invite and in the DHT, says where it can be reached. A peer needs
  nothing: every hub speaks relays, and dials the one a peer's address
  names. The hop to the relay is TLS with a certificate the relay makes
  for itself (`tessera_relay::tls`) — no domain, no certificate authority.
  What vouches for it is its fingerprint, carried only where something
  already authenticates it: in the relay's address the owner pastes
  (`<key>#<fingerprint>`), in answers from the relay's own key over the
  mailbox, in invites, and in pairing — each hub vouching only for its own
  relay. Every hub checks relay certificates against what it was itself
  told (`tls::Pins`, one table per endpoint) and refuses a relay nobody
  vouched for; a relay with a public CA's certificate, named in
  `TESSERA_NAT_RELAYS`, is checked the ordinary way. Inside it, what
  crosses is still the two hubs' own QUIC, end to end.
  A relay any hub may use carries anyone's connections, capped per
  connection; one kept for named owners (`--owners`) carries them, the
  hubs they let in, and — while an owner's invite is open — newcomers, so
  they can pair through it (`Request::Expect`; `tests/live_relay.rs`, with
  every endpoint reachable *only* through the relay). Other iroh relays
  are used only when the owner names them, in `TESSERA_NAT_RELAYS`.
  Tessera ships with none.

Until 2026-11-03 the internet mode used iroh's `N0` preset: Number 0's DNS
server for finding hubs and Number 0's relay servers for crossing routers.
They forwarded only ciphertext, but they saw which hubs were online and who
dialled whom, and live sharing across routers depended on them. Checked
after the change, with two release daemons and a release relay on the
internet setting: the hubs paired and shared live, the owner reached the
relay knowing only its key, and neither daemon held a single TCP connection
— no relay socket, no lookup request — only its QUIC sockets and mDNS.

## The wire

ALPN `tessera/share/1`. One request per bidirectional stream: a JSON header
and an optional run of raw bytes each way (`wire.rs`), so an original photo
is never base64'd into JSON. Headers are capped at 16 MB, bodies at 256 MB,
checked before anything is allocated.

## In the daemon

The daemon joins the network at start-up as the library's hub, with its key
in `hub.key` beside the database and received photos in `received/`. Peers
see it as `TESSERA_HUB_NAME`, or the machine's name. `TESSERA_NETWORK=loopback`
keeps it on this machine (no relays, no lookup) — for tests, and for two
hubs on one box. A library that cannot reach the network starts without
sharing; the endpoints then answer 503 and say so, and nothing else is
affected.

The owner's endpoints are under `/api/share` (`share_api.rs`): invite, pair,
unpair, share a scope on the three dials (`POST /api/share/shares` takes
`scope`, or `album` as shorthand for a scope of one), see what a scope would
share before granting it (`POST /api/share/preview`: how many photos, and
the name the peer would see), let a share's agents in or out
(`PUT /api/share/shares/{id}/agents`), stop sharing, read a peer's audit — and, the other way, ask a peer what it shares, look through it
(photos stream through this daemon and are not stored), and send photos
into it. A refusal from the other hub comes back as a 403 in its owner's
words. The **Sharing** screen does all of it.

## While one side is offline

iroh connects two hubs that are both up. For a peer to look through a share
while the owner's computer is off — or to add to it — the owner leaves it on
a **relay** (`crates/tessera-relay`): a small mailbox anyone can run on a
machine that stays on (`tessera relay`, or the `tessera-relay` binary). The
owner sets its address on the Sharing screen or as `TESSERA_RELAY`; peers
learn it when they pair, and again each time they ask what is shared.

**The relay is trusted with availability and nothing else.** It holds
queues, each owned by the hub key that made it; the owner says which other
keys may read each one, or drop things into it. It enforces that, but no
hub relies on it: everything it holds is sealed before it arrives
(`seal.rs`), and it sees keys, sizes and timings — never a photo, a place,
an album name, or a content hash. The end-to-end check reads the relay's
database and confirms none of them are in it.

**What the owner leaves** (`relay.rs`, on a timer and whenever a share
changes):

- a **manifest** per share, sealed to that peer alone — an ephemeral X25519
  agreement with the peer's hub key, XChaCha20-Poly1305 — and signed inside
  by the owner. It is exactly what a live list would answer, through the
  same `policy` code: vaulted, sensitive and missing photos are absent, and
  the memory dial decides what is said about the rest.
- each photo **once** per **collection** — the photos of one scope, however
  many shares hold it, filed under the scope's canonical key — in the
  collection's queue, sealed under its **collection key** and named by a
  hash keyed with a secret only the owner holds, so the relay cannot test a
  content hash it knows. A collection is one scope, never one album: a peer
  given part of an album must not hold keys that open the rest of it, so a
  narrower share of the same album is sealed again under keys of its own. Previews and
  originals have **separate keys**: a previews-only peer cannot open an
  original even if it fetches one.
- the collection keys themselves travel inside each manifest — the preview
  key to everyone whose share carries pictures, the original key only to
  those whose share carries originals.

**Rotation.** When a peer loses a share, or drops from originals to
previews, the collection starts a new **epoch** with new keys; the relay is told
to stop serving that peer, and whatever is added afterwards is sealed under
keys it never held. Peers still entitled are handed every epoch's keys. What
the revoked peer already collected stays with it — the same cryptographic
reality as a live share.

**What the peer does** (`sync`): collects its manifests into `mirror/` in
its own library, opens each under the pinned owner key — a manifest that
does not open is ignored, so a relay can withhold but not invent — and
collects the previews. Each photo's digest is in the signed manifest and is
checked when it is opened, so a relay cannot swap one photo for another; a
manifest older than the one already held is refused, so it cannot roll a
share back either. A share that was withdrawn is removed from the mirror on
the next sync. Originals are collected when someone opens one.

When the owner does not answer a dial within six seconds, the daemon answers
from the mirror and says so — `offline: true` and when it was collected —
and does not dial that hub again for thirty seconds, so a grid of previews
does not wait six seconds per photo.

**Contributions** go to the owner's **inbox** queue, which contributing
peers may write to and not read. Each is sealed to the owner and signed by
the sender; the relay's word for who left it is checked against that
signature. The owner imports them at the start of its next publish under
the same rules as a live contribution — the share must still be live and
still allow it — and the audit says *via the relay*. This also means a
contribution sent while the owner is offline no longer waits on the owner's
import.

**Audit.** Leaving a manifest is recorded against the peer it was left for
(`relay` in the log): it was not asked for, but it is what went where.

## Kept offline

A peer collects previews of every share at each sync; an original comes
from the relay when it is opened, and is kept. A share that carries
originals can also be **kept here** ("keep its originals on this
computer", under what the peer shares with you): its originals are then
collected ahead at every sync, so the whole share opens with the owner
away *and* the relay out of reach (spec §9.2, "cached or stream-only").
The setting lives in the mirror beside the share's manifest; switched
off, the originals only it kept are deleted and its previews stay; a
withdrawn share takes its setting with it. The screen says how many are
here and their size, and looks again while the rest are being collected
(`Mirror::{keep_originals, kept}`, `PUT
/api/share/peers/:id/remote/:share/offline`; `tests/edit.rs`). Checked
with two release daemons and a release relay: kept from the screen, then
with both the owner and the relay stopped, both originals came back byte
for byte.

## What is not built yet

- **The audit keeps every request; the screen groups them.** A run of
  fetches through one share is one line saying what went (`fetch ×7 · 6
  previews, 1 original · 2.2 MB`), and opens to the requests themselves;
  any other request repeated with the same answer is one line with a count.
- **A live contribution answers once it is imported** — on purpose. That
  is what lets the sender be told it landed. Measured between two release
  daemons on loopback with 2.5 MB field photos: 0.38–0.44 s each, sending,
  import and preview together. Answering first would save a fraction of
  that and leave the sender guessing. One made while the owner is offline
  is queued in its inbox instead.
- **Several relays, every one kept whole.** The owner may give more than
  one relay (`;` between them): shares are published to each, with what
  each holds recorded under its key (migration **0034**), so any one can
  serve them; peers learn the whole list at pairing and collect from the
  first that answers, and live connections go through every relay that
  carries them, iroh moving home when one goes down. A relay that does not
  answer is taken for gone for half a minute, so the others are asked
  without waiting on it (`tests/fallback.rs`: the first relay stopped with
  the owner away, the peer synced and opened an original from the second).
  Found on the way: the record of what a relay holds was not tied to a
  relay, so changing the relay address left the new one without the photos
  the old one had — a relay added now is given everything. There are no
  project-hosted relays — by design (see *No one in the middle*).
- **A relay at home asks its router.** On a machine with a public address
  the relay finds it and everything just works. Behind a home router it
  asks the router to forward its live port — by UPnP, NAT-PMP or PCP,
  through iroh's own port mapper, which already does the same for iroh's
  UDP port — and advertises the router's public address and the port
  outside, renewed while it runs and given back when it stops
  (`tessera_relay::forward`, `--no-forward` to leave the router alone).
  When the router does none of the three, or its own address is not public
  (a second router, a carrier's NAT), the relay says so and what to do by
  hand: forward TCP 3340 and start it with `--host`. Not yet tried against
  a router that answers: the one where it was built answers none of the
  three (`cargo run -p tessera-relay --example router` asks a network's
  router which it answers, and forwards nothing). No hub with no relay at all, and no peer of one, can cross two
  closed routers — that is the price of nobody's server in the middle.
- **Rotation does not reseal what is already there.** Photos sealed under an
  old epoch stay under it; a revoked peer that kept those keys and colludes
  with the relay could read photos it had access to anyway.
- **A face is carried only where it was.** Across a re-detection a face
  is matched by where it is in the photo. A file read turned another way
  than before — a decoder that starts honouring a rotation it ignored —
  matches nothing, and its faces stay *earlier* with their people, boxes in
  the old frame.
- **Counting a big scope costs a little.** About 0.1 s for a share of
  50,000 photos, the owner's "more while unlocked" count included
  (`tests/perf.rs`). The Sharing screen counts each live share, so a dozen
  whole-library shares would take a second to open.
- **Agents see previews, not originals.** A look is one preview at a
  time, asked live. An agent cannot fetch a share's originals, nor look at
  anything from a copy kept off the relay.
- **Spaces are one owner's.** A space lives on the hub that made it; when
  that hub is offline its members read it from the relay like any share and
  their additions and removals wait in its inbox. A
  photo a member added and another took out stays in the owner's library
  under `received/`, for the owner to keep or delete. A space's dials are
  fixed when it is made.
- **Stories are told from facts, not looked at.** The best photos are the
  best by the appearance score — sharpness, exposure, colour — not by
  who is in them or what they show. A space of someone tells their
  story from everyone's photos of them, but a story never says who else is
  in a photo: names stay on the owner's side.
- **A hub that moves is found by a new invite.** A restarted hub comes
  back on the port it had, so its peers' kept address still works; on the
  internet setting mDNS finds it nearby, and the DHT finds it through its
  relay, if it has one. It cannot be found when its address changed and
  none of those reach it: a home connection given a new address with no
  relay, a hub whose port was taken while it was off, and anything on
  `TESSERA_NETWORK=loopback`, which has no lookups at all. Its peers cannot
  reach it until it sends a fresh invite. Redeeming that from a hub already paired is not refused — it
  refreshes the address on both sides, at once, without waiting out the
  memory of the failed dial.
- **A duplicate contribution tells the sender something.** If a peer uploads
  bytes the owner holds but has not shared, the photo does not appear in the
  album, which says the owner has it. The sender already had the bytes; this
  is noted, not fixed.
