# Vaults

A vault is a part of the library you have put away. You make them, name them,
lock them, and decide who else ever sees one. A photo is in at most one.

**The lock is the only thing that decides visibility.** Sealed, a vault's
photos are not in the timeline, not in what search answers, not in any count,
not in the brain, and not reachable by any agent. Unlocked, they are ordinary
photos again and everything the library knows about them is yours to see.

That sameness is the point. A vault that hid photos from the grid but left
them in the count, or refused their pixels but served their text, would be
announcing that something is there — and a hiding place everyone can see the
shape of is not one.

## What this changes from the spec

The master spec (§9.1, Design Law 6) makes `vaulted` the top of a sensitivity
ladder and says vaulted content is *"excluded from everything, period —
federation, spaces, exports, cloud inference, and (by default) local agents —
regardless of any grant"*.

Three deliberate departures:

1. **Vaults are containers, not a tier.** One boolean meant one hidden area,
   with nothing to name and nothing to arrange. The owner makes as many as they
   want.
2. **A vault can be shared.** The spec's rule made the vault a dead end: a
   thing could be hidden but never deliberately shown to anyone. Sharing turns
   the exclusion from absolute into exact — invisible to everyone except the
   people the owner named.
3. **A vault can be given to a brain off this computer — if the owner says
   so** (owner's call, 2026-11-16; `docs/brains.md`). Never by default: it is
   its own tick-box inside the cloud warning, worded as the strongest of them,
   and only photos in a vault that is open are sent — the same rule as
   sharing one. Every photo sent is recorded.

What has *not* changed is what the absence looks like from outside. A peer a
vault is not shared with is never told it is empty, or refused, or that it
exists (spec line 325): not in search, not in counts, not in any rollup their
queries touch. They cannot tell a vault they cannot see from a vault that was
never made.

## Where the enforcement lives

One predicate, `SqliteStore::visible`, carried by every query that answers
*what is in the library*. Single-photo reads go through `get_visible_photo`.

This is deliberate. The old rule was written by hand in nine queries and absent
from thirty, which is how a vaulted frame came to stand for a burst in the grid
while the same daemon refused its pixels, and how `/api/photos/:id` came to
serve a vaulted photo's location, EXIF, recognised text and captions in full.
A rule repeated by hand is a rule that drifts.

`PhotoStore::get_photo` still answers with everything, because the enrichment
passes have to be able to work on a photo you have put away. Locking a vault
hides a photo; it does not make the library stop understanding it.

## Three places that are stricter than the lock

- **Faces.** A photo in a vault never enters the face layer, open or not.
  Clusters are cross-photo, so a face embedded while a vault was open would
  still be in its cluster after it was sealed.
- **Rollups.** Pass 4 skips anything in a vault for the same reason and a worse
  one: a rollup is written down. A digest generated while a vault happened to
  be open would sit in the table, in prose, afterwards — the one place where
  locking again could not take something back.
- **Agents.** By default no agent sees a photo in a vault, open or not.
  Unlocking is for the person at the keyboard, not for everything that happens
  to be connected. The owner can let one named agent into one vault (spec
  §9.1), from that agent's page: it is stored as a grant, `vault:{id}`, beside
  the agent's tool rules and cleared with them. Even then the agent sees in
  only while the vault is unlocked — the grant says *who* may look, the lock
  says *whether anyone can* — and only through the read tools: it cannot tag,
  edit, re-tier or put on the owner's screen what it can see, and the
  knowledge graph and the context resources never contain a vaulted photo to
  begin with. Deleting a vault deletes every grant into it, so a later vault
  given the same id inherits nothing.

## Sharing a vault

A vault is shared the way anything else is: a share, to one peer, whose
scope names it (`Selection::vault`; the first menu of a row on the Sharing
screen lists vaults under albums). Three rules on top of the ordinary ones
(`docs/sharing.md`):

- **Only a share that names the vault reaches into it.** A share of a place,
  an album, a folder never takes in a photo that is in a vault — open or
  not — even when the photo is filed under that place or sits in that album.
- **Only while it is unlocked.** The lock decides for peers exactly as it
  does for the owner's own screen and for agents: the share says *who* may
  look, the lock says *whether anyone can*. Sealed, the share holds nothing,
  and a peer who knows a photo's hash is told there is no such photo.
- **Only live, never from a relay.** What waits on a relay is read while the
  owner is away — when a vault is sealed again (on restart, by default). So
  nothing in a vault is ever left there, sealed or not, and a peer looking
  through a share offline sees none of it.

Sensitive photos stay out even inside a shared vault. A peer the vault is
not shared with is told nothing: not its name, not that a share of theirs
skips something. The owner's own count says how many go out while it is
unlocked, so a share of a sealed vault reads as sealed, not empty.

**Deleting a vault ends every share into it** (revoked, so the audit still
says what was given). The photos may have gone back into the library or into
another vault, and the owner shared a vault, not wherever its photos went
next — and SQLite gives a deleted vault's id to the next one made, which
must not inherit a share the owner never made for it.

The free-text "shared with" record from before there were peers to name is
gone (migration 0024). It was never carried anywhere, and its names were not
turned into shares: a name typed in a box is not a grant.

## Two choices the library refuses to make for you

- **Deleting a vault** asks what becomes of its photos: back into the library,
  into another vault, or out of the library altogether. There is no default,
  because the two obvious readings of "delete this vault" are opposites. The
  last of the three removes the library's rows and does not touch the files on
  your disk — forgetting a photo and destroying it are different acts, and only
  one of them is ours.
- **Re-locking on restart** is a setting per vault, on by default. "I left it
  open on purpose" and "I forgot to close it" are the same state to everyone
  but you.

## What is not built

- **A vault for a peer while the owner is away.** Shared vaults are live
  only, by design (above). Carrying one through a relay would need the lock
  to mean something there — keys the owner hands out on unlock and rotates
  on lock — and that is a slice of its own, if it is ever wanted.
