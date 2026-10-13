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

## What a peer can have

Default deny. A **share** grants one album to one peer with the three dials
of §9.2:

| Dial | Values | What it decides |
|---|---|---|
| Role | `view` · `contribute` · `admin` | whether the peer can add photos (admin is reserved) |
| Content | `none` · `thumbnails` · `full` | which pixels: none, previews, or the original bytes |
| Memory | `none` · `facts` · `rich` | what the library knows: dates only; + places; + descriptions |

Every request is decided on the owner's hub, against the store, at the time
it is asked (`policy.rs`, Design Law 5):

1. **Who.** A key nobody paired with may redeem an invite and nothing else.
2. **Which share.** Only the peer it was granted to, only until it is
   revoked. Revoked, someone else's and never-existed are one answer — *no
   such share* — so a peer learns nothing about what else the hub holds.
3. **Which photos.** The album, less anything in a vault, anything tiered
   sensitive, and anything no longer in the library. Those are not refused;
   they are absent — not listed, not counted, and not fetchable by hash
   (spec §9.5). Photos are named between hubs by content hash, never by the
   owner's row ids.
4. **How much of each.** By the dials. Face and person data is never sent at
   any level (Design Law 7); nothing in the sharing path reads the face layer.
   A stand-in's placeholder caption is never sent as a description.
5. **What they may add.** A contributing peer's photo is written under
   `received/peer-{id}/`, imported like any other, added to the shared album
   and recorded as theirs. Bytes the owner already holds are *not* pulled
   into the album: a photo of the owner's own does not start travelling to
   every member of a share because someone uploaded the same file.

**Revocation** takes effect on the next request. What the peer already
received stays with them — that is cryptographic reality, not a bug, and the
spec says so. Unpairing revokes every share with the peer and forgets its
key; its history stays, so the audit still says who.

**Audit.** Every request is logged per peer — what was asked, whether it was
answered, what was returned or why not. A stranger's knock is logged too,
under the key that knocked.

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
unpair, share an album on the three dials, stop sharing, read a peer's
audit — and, the other way, ask a peer what it shares, look through it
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
- each photo **once**, in the album's queue, sealed under the album's
  **collection key** and named by a hash keyed with a secret only the owner
  holds, so the relay cannot test a content hash it knows. Previews and
  originals have **separate keys**: a previews-only peer cannot open an
  original even if it fetches one.
- the collection keys themselves travel inside each manifest — the preview
  key to everyone whose share carries pictures, the original key only to
  those whose share carries originals.

**Rotation.** When a peer loses a share, or drops from originals to
previews, the album starts a new **epoch** with new keys; the relay is told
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

## What is not built yet

- **Audit is per request.** Opening a shared album logs its list and every
  preview separately — honest, and noisy. Grouping a burst of fetches into
  one line is for the screen, not the log.
- **Live contributions still import before they answer.** A contribution
  made while the owner is *online* waits on its import, as before; one made
  while it is offline is queued. Queueing every batch through the inbox
  would make the live path non-blocking too.
- **Previews only, originals on demand.** A peer collects previews in the
  background; an original comes from the relay when it is opened. An
  "available offline" switch per share would collect originals ahead.
- **One relay per hub.** The spec's project-hosted relays (the Together
  tier) and relay fail-over are not built; any self-hosted relay works.
- **Rotation does not reseal what is already there.** Photos sealed under an
  old epoch stay under it; a revoked peer that kept those keys and colludes
  with the relay could read photos it had access to anyway.
- **Scopes beyond one album.** People, places, date ranges, tags and folders,
  and exclusions, from §9.2.
- **Shared vaults.** A vault records who it is shared with; album shares
  never carry vaulted photos at all. Carrying a shared vault is its own
  slice, and has to keep the rule that a peer it is not shared with is never
  told it exists.
- **Sensitive photos, deliberately added.** §9.1 allows it; nothing here
  does yet.
- **Spaces, federated MCP, artifacts.** §9.4, §9.3, §10.5.
- **A duplicate contribution tells the sender something.** If a peer uploads
  bytes the owner holds but has not shared, the photo does not appear in the
  album, which says the owner has it. The sender already had the bytes; this
  is noted, not fixed.
