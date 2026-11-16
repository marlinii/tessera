# Brains

Tessera has no AI of its own, ships no model, and never fetches one by
itself. Everything a model does in the library is off until the owner adds a
**brain** for it:

| capability | what it does | can be done by |
|---|---|---|
| Descriptions | a sentence or two saying what a photo shows | a local model or a service |
| Reading text | signs, tags, papers — searchable | a local model or a service |
| Tags | what is in a photo, from a fixed vocabulary | a local model or a service |
| Search by meaning | "a red truck at a job site" | a local model |
| Faces | finding faces, telling people apart | a local model — never a service |
| Painted styles | Studio redrawing a photo as watercolour, oil, pencil | a local model |

Everything else — timeline, places from GPS, albums, vaults, quality and
colour, burst keepers, sharing, exports, receipts, Studio's plain styles —
works with no brain at all.

The owner's choice, made 2026-11-16: *"a user can … use a local or cloud
model for whatever they choose, but this should be emphasized in a pop-up that
if they run anything besides a local model on their vaults, or photos and
general, they should be aware of consequences of it going to the cloud."*

## Two kinds of brain

**A local model** — one Tessera knows how to run, on this computer. The Brains
screen lists them with publisher, size and licence. If its files are already
here (`present`, which only looks on disk), *Use it*. If not, *Get it…* asks
again with the size, publisher and licence in the question, and only on *Yes*
is it downloaded — from its publisher, never from us — and checked against a
pinned SHA-256. At start, a local brain whose files are missing is marked
missing and left alone.

| model | does | size | licence |
|---|---|---|---|
| Moondream 2 | descriptions | 1.6 GB | Apache-2.0 |
| ocrs | reading text | 20 MB | see ocrs-models |
| CLIP ViT-B/32 | search by meaning, tags | 600 MB | MIT |
| YuNet + SFace | faces | 39 MB | MIT / Apache-2.0 |
| Stable Diffusion 1.5 | painted styles | 2.1 GB | CreativeML OpenRAIL-M |

A build includes only the code for these (`--features
clip,ocr,moondream,faces,studio`, the package default) — never their weights.

**A service** — a model server the owner connects, in either of two dialects:
OpenAI-compatible `…/chat/completions` (OpenAI, llama.cpp's `llama-server`, LM
Studio, Ollama, vLLM and most hosts) or Anthropic's `/v1/messages`. The
owner gives an address, a model name and, if it needs one, a key. The key goes
to the system keychain ("Tessera brain keys"), never into the library.
*Test it* asks the service about a picture Tessera draws — red on one side,
blue on the other — never one of the owner's.

## Where a brain really runs

Every service brain is placed when it is added (`service::locate`):

- **this computer** — a loopback address, with nothing to say it forwards;
- **your network** — a private address (`192.168.…`, `10.…`, `.local`);
- **the internet** — anything else.

An address on this computer is not proof that photos stay on it. **Ollama
answers on `localhost` for its cloud models and runs them on Ollama's
servers.** So when the server on this computer is Ollama, Tessera asks it
(`/api/tags`) which its model is; a model carrying a `remote_host` is placed on
the internet, at that host — e.g. *ollama.com (through Ollama on this
computer)*. Found on this machine: every Ollama model installed here was a
`-cloud` model.

A program on this computer could still pass photos on without saying so. Tessera
can only place a server by what it can see; the Brains screen says where it
found each one.

## The warning

A brain that is not on this computer is given a capability only after the
owner reads and accepts `CLOUD_WARNING` (`tessera-core/src/ai_brain.rs`), shown
as a pop-up that cannot be dismissed into a yes:

- what leaves (the picture — and everything in it, including stamped
  addresses and coordinates) and what does not (file name, location, date,
  camera details: the picture is re-encoded from its pixels, at most 1568 px);
- that once sent, keeping, access, training use and law are the
  destination's, not Tessera's, and Tessera cannot take a photo back;
- that it is the whole library and every photo added later, with the number
  that would go now;
- three tick-boxes, all off: **sensitive photos, screenshots and documents**;
  **photos in vaults** (only while their vault is open); and *I understand*,
  without which the send button stays disabled.

The server enforces it, not only the screen: `PUT /api/brains/assign` for a
brain off this computer is refused unless it carries the current warning's
version (the hash of its words — change a word and every acceptance of the old
words no longer counts).

## What a brain off this computer is given

The store's work lists for that capability join a reach filter
(`SqliteStore::reach_sql`), so a photo held back is not "pending" anywhere:

- **Not ticked: sensitive.** Photos marked sensitive — and screenshots and
  documents, because whether one holds a conversation or a passport is only
  known once it has been read, so it is not sent to be read. Nothing goes
  before the local appearance pass has looked at it and tiered it.
- **Not ticked: vaults.** Nothing in a vault. Ticked: only photos in a vault
  that is open — the same rule as sharing a vault.

A brain on this computer is given everything, as before.

## The record

Every photo handed to a brain off this computer is recorded at the moment it
is handed over (`ai_send`, migration 0039): which brain (by the name it had),
where, for what, when. The Brains screen shows the totals; a photo's panel
lists each time it was sent; the header says *☁ photos leave this computer* on
every screen while any capability does. Removing a brain stops it and destroys
its key; what it found, and the record of what it was sent, stay.

## What a service is asked

- Descriptions: one or two plain sentences, only what can be seen, no guessing
  who anyone is.
- Text: every legible line, exactly as written, or `NONE`.
- Tags: chosen only from the same 132-label vocabulary the local tagger uses —
  so "utility pole" and "power lines" still make a workday a job.

A reasoning model's `<think>` is stripped. A service that declines a photo
(`stop_reason: "refusal"`, `finish_reason: "content_filter"`) is recorded as
having found nothing in it, so it is not asked again and again. After any
other failure the brain is left alone for a minute before being asked again,
and the screen says why.

Anthropic requests use API version `2026-10-21`, `effort: low` on models that
take it, and — on the models that support it — the service's own fallback
model when one declines (`fallbacks: "default"`, same service, same
destination). The suggested model is `claude-opus-5-5`; the owner may type any.

## Measured

A local vision model already on this machine — Qwen3.6-35B-A3B with its vision
projector, under `llama-server` on `127.0.0.1:8080` — as a service brain, on
one real pole photo:

- test card: "Red and blue" (12 s);
- description: *"A tall wooden utility pole stands vertically on the right
  side, paired with a shorter pole to the left, surrounded by dense green
  trees and bushes under a bright blue sky…"* (136 s);
- text: `MAW` / `Index number: 322` / `Jul 1, 2026 10:13:44 AM` /
  `38.77659235 -90.21287411` / `11345 Cadigan Drive` / `St. Louis County` /
  `Missouri` — the overlay line ocrs had read as "naexnum" (103 s);
- tags: utility pole, power lines, tree, clear blue sky, map (314 s — the
  long vocabulary prompt and the model's reasoning).

Slow on a CPU, and better at reading the overlay than the bundled reader ever
was.

## Not built

- **Search by meaning through a service.** No standard API puts pictures and
  words in one space. A service could search descriptions by meaning instead.
- **Painting through a service.**
- **Telling a local server that forwards elsewhere** from one that does not,
  beyond Ollama's own `remote_host`.
