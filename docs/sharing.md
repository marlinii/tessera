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

## What is not built yet

- **Audit is per request.** Opening a shared album logs its list and every
  preview separately — honest, and noisy. Grouping a burst of fetches into
  one line is for the screen, not the log.
- **Contributions import before they answer.** The sender waits while the
  owner's hub decodes and previews the photo; in a debug build a 12 MP JPEG
  takes seconds. Fine for a handful; a batch wants a queue.
- **Encrypted collections and relay queues.** iroh encrypts every connection
  end to end, and relays only ever see ciphertext, so today both hubs must be
  online at once. The spec's per-collection keys (wrapped to each peer, and
  rotated on revocation) are for syncing through a relay while one side is
  offline; they arrive with that.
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
