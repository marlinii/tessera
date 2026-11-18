# Brains

Tessera has no AI of its own, ships no model, and never fetches one by
itself. Everything a model does in the library is off until the owner adds a
**brain** for it:

| capability | what it does | can be done by |
|---|---|---|
| Descriptions | a sentence or two saying what a photo shows | a local model or a service |
| Reading text | signs, tags, papers — searchable | a local model or a service |
| Tags | what is in a photo, from a fixed vocabulary | a local model or a service |
| Search by meaning | "a red truck at a job site" | a local model (over pictures) or a service (over each photo's words) |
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
| Stable Diffusion 1.5, with inpainting | painted styles, and painting beyond a photo's edges | 3.8 GB | CreativeML OpenRAIL-M |

A build includes only the code for these (`--features
clip,ocr,moondream,faces,studio`, the package default) — never their weights.

**A service** — a model server the owner connects, in either of two dialects:
OpenAI-compatible `…/chat/completions` (OpenAI, llama.cpp's `llama-server`, LM
Studio, Ollama, vLLM and most hosts) or Anthropic's `/v1/messages`. The
owner gives an address, a model name and, if it needs one, a key. The key goes
to the system keychain ("Tessera brain keys"), never into the library.
*Test it* asks the service about a picture Tessera draws — red on one side,
blue on the other — never one of the owner's.

## Signing in to a provider

The Brains screen offers every provider in `tessera-ai/src/providers.rs` by
name — llama.cpp, LM Studio, Ollama and Jan on this computer; Anthropic,
OpenAI, Google (Gemini), xAI, Mistral, Groq, OpenRouter, Together, Fireworks,
DeepInfra, Hugging Face, NVIDIA, Cohere, Perplexity, Cerebras, SambaNova,
Novita, Nebius, Alibaba (Qwen), Moonshot (Kimi), Z.ai (GLM), DeepSeek, Ollama
Cloud, Azure OpenAI / Foundry and Amazon Bedrock — and any other by its
address, in either dialect. A provider is only an address, a dialect and where
its keys are made, so one that is missing is not shut out.

**Sign in** sends the key to the provider (`POST /api/brains/sign-in`) and
nothing else: it asks which models the key may use, and the owner picks one
from the list. The key is kept — in the system keychain — only when the brain
is added. What signing in can honestly say differs by provider, and the screen
says which:

- most refuse a wrong key outright (checked live with a fake key: OpenAI and
  Anthropic 401, Google 400);
- seven show their list of models to anyone (OpenRouter, DeepInfra, Hugging
  Face, NVIDIA, SambaNova, Novita, Ollama Cloud), so the list proves nothing
  about the key — Tessera asks again without the key to find this out, and
  says the key is unchecked until *Test it*;
- Perplexity and Bedrock list no models: the owner types the model's name.

Every address was checked to exist on 2026-11-16 (no key: 401/403, a public
list, or — for the two that list nothing — their chat address answering). None
was used with a real key: **no provider but the local llama-server has
described a photo here.** A model that cannot see pictures fails at *Test it*,
which is what that button is for.

### With a subscription instead of a key

An owner who pays for a plan has no API key, and the providers do not let
another program sign in as them. What was found, 2026-11-16 (reported by the
press and forums; the providers' own current terms are the authority):

- **Anthropic** blocks Claude plan sign-ins outside its own apps (enforced
  since early 2026). Its own Claude Code, run headless (`claude -p`), is
  allowed and — since mid-2026, reportedly — is counted against a separate
  monthly credit for programs rather than the plan's main allowance.
- **OpenAI**'s "Sign in with ChatGPT" is a partner program Tessera would have
  to be admitted to. Its own Codex app runs with a ChatGPT sign-in; its docs
  recommend an API key for programs but do not forbid this.
- **Google** forbids other software from using a Gemini CLI sign-in and has
  suspended accounts for it. **There is no Gemini subscription route here,
  on purpose**; a Gemini API key is the way.
- **Ollama**: `ollama signin`, then its cloud models work through the Ollama
  brain as they already did — see [Ollama Cloud](#ollama-cloud).

So a subscription brain is the provider's **own app**, used on Tessera's
terms (`tessera-ai/src/apps.rs`): *Claude plan — through Claude Code* and
*ChatGPT plan — through Codex*. Three things hold (owner's call, 2026-11-16:
sign-in in the app, for the app only, and the model sees only what the app
allows):

1. **Signed in from Tessera, for Tessera alone.** Each app is run with a
   private home in the library's folder (`brain-apps/<app>`, owner-only;
   `CLAUDE_CONFIG_DIR`, `CODEX_HOME`). *Sign in with your plan* on the Brains
   screen starts the app's own sign-in there and relays what it says: for
   Codex, OpenAI's page and a one-time code to type on it; for Claude Code,
   Anthropic's page and a box to paste back the code it shows. The owner
   signs in with the provider, in their browser. Tessera never sees a
   password, and the token stays in the app's private home. A sign-in the
   owner has in the same app for their own work is not used and not touched;
   *Sign out here* removes only Tessera's.
2. **The model sees one picture.** Every question runs the app inside an
   operating-system sandbox (`apps::confined`, bubblewrap): what exists for it
   is the system's programs, the app, its private home, and a folder made for
   that question holding the one picture — removed afterwards. The owner's
   home, photos and library are not there to be read, whatever text in a
   picture tells the model to do. Claude Code is additionally given the `Read`
   tool only and allowed that one file. Without bubblewrap (not Linux), Codex
   is refused; Claude Code runs on its own rule alone.
3. **Photos go to the provider** as with a key: the brain is placed on the
   internet, the warning applies, every photo is recorded.

Whose allowance it draws on and at what price is the provider's to say; a
whole library through a plan can use a month's allowance up, and the screen
says so before the brain is added.

Building the sandbox, its own test caught the first version exposing
everything: with Node installed system-wide, "the app's installation" resolved
to `/`. An installation is now only a Node tree the program is really inside,
and never the root.

Verified against the real apps (Claude Code 2.1.325, Codex 0.130): both start
inside the sandbox and see only an empty private home; sign-in started from
Tessera returns Codex's page and code and Claude Code's page; adding a brain
before signing in is refused; cancelling leaves no process behind (each
sign-in runs in its own process group — Codex's helper outlived a plain kill);
the owner's own sign-ins in both apps were untouched throughout. **Not yet
done by anyone: completing a sign-in from the Brains screen** (that is the
owner's, in a browser).

A real question, 2026-11-16, with the owner's word, through the sign-ins
already on this machine and the same sandbox (`examples/apps_ask`): **Claude
Code answered the test card — "Red (left) and blue (right)." — in 5.9 s.**
Codex could not: its ChatGPT sign-in here had expired months before, though
`codex login status` still said "Logged in" (it only checks that the file is
there). So "signed in" for Codex means "has a sign-in", and an expired one is
found at the first question and said as that (`apps::why`), not as the app's
first line of noise. A Codex answer has therefore still not been seen.

Not built: one sign-in shared by several brains (each brain keeps its own copy
of a key), OpenAI's partner sign-in, and Google Vertex AI, whose sign-in is a
Google Cloud account rather than a key.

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

## Search by meaning through a service

No provider's API puts pictures and words in one space, so a service cannot
search pictures. What most offer is an embedding for text. A search brain that
is a service therefore works on each photo's **portrait in words**
(`tessera-ai/src/words.rs`): its description, tags, the text read in it, place
and month — never a path or a file name. "A red truck at a job site" finds the
photo whose description says so; a photo nothing has described is found by
place and date alone.

- It needs an **embedding model** (OpenAI-compatible `/embeddings`), which is
  a different model from one that looks at pictures — a second brain at the
  same provider. *Test it* tries a brain both ways and says which it is.
  Anthropic-dialect and subscription brains make no embeddings and are not
  offered for search.
- What is sent is the words. Off this computer, the warning says so, the same
  tick-boxes hold sensitive photos and vaults back, and each photo whose words
  were sent is recorded.
- When a photo's words change — a description arrives, a tag is added — its
  vector is dropped (`reindex_fts`) and made again.

One sign-in serves every brain at a provider: adding a second brain at an
address that already has a key reuses it, and the key is destroyed only when
the last brain using it is removed.

**Measured, 2026-11-17**, with Google's **EmbeddingGemma** (622 MB) in Ollama
on this computer as the search brain — placed *on this computer*, so no
warning, nothing sent — over six pole photos described by the local vision
model (llama-server, about three minutes a photo). Every query below put the
right photo first, though none repeats its description's words:

| query | first | its description says |
|---|---|---|
| "a truck parked by a house" | #6 | "a white pickup truck is parked near a house" |
| "pickup in the background" | #6 | (same) |
| "transformer on a pole in a yard" | #6 | "a pole with a transformer … in a grassy yard" |
| "a pair of poles next to each other" | #3 | "two tall wooden utility poles" |
| "grey overcast day" | #5 | "against a cloudy sky" |
| "roof of a building behind leaves" | #5 | "foliage … partially covering the shingled roof" |
| "Woodhaven Avenue" | #1 | the address the overlay names |
| "photo taken in Ferguson" | #2 | its place |

*Test it* recognised it as an embedding model (768 numbers a text), and the
sign-in listed it among Ollama's 40 models. For an owner with Ollama, this is
the recommended search brain: `ollama pull embeddinggemma`.

Ollama Cloud offers no embedding model (its public catalog, 24 models, was
checked) — Google's models there (Gemma, Gemini Flash) are chat models.

## Ollama Cloud

Ollama runs its larger models on its own servers, reached two ways, and
Tessera takes both (checked against Ollama's docs and its live API,
2026-11-18):

- **Through Ollama on this computer** — the recommended way. Run
  `ollama signin` once; models tagged `…-cloud` / `…:cloud` then answer on
  `localhost`, signed by the local install's own key. Tessera keeps no key
  for them, and places them on the internet at ollama.com
  ([Where a brain really runs](#where-a-brain-really-runs)).
- **Directly, with an API key** (*Ollama Cloud* in the list):
  `https://ollama.com/v1`, `Authorization: Bearer`. Make a key for Tessera
  alone — Ollama's keys never expire, so revoke it when the brain goes.
  Model names have no `-cloud` here (`gemma4:31b`).

Either way, Tessera asks Ollama's own `/api/show` about each model — the
model's name is all it sends — and acts on what it says
(`service::ollama_model`):

- **Only a model that sees pictures is given photos.** Most of Ollama's
  cloud catalogue is text only (GLM 5.2/5.3, DeepSeek V4 Pro, Nemotron,
  gpt-oss). The model list marks each one *sees pictures*, *search by
  meaning*, *text only* or *retired*, and giving a text-only model
  Descriptions, Text or Tags is refused — rather than letting it answer about
  a picture it never saw.
- **Retired models say so.** Ollama retires cloud models as newer ones
  arrive (24 served on 2026-11-18; dozens retired since June). A retired
  model answers `410 Gone` with the replacement, e.g. *"glm-5 was retired on
  July 15, 2026. Try glm-5.3-flash:cloud."* That sentence is shown in the
  list (where it cannot be chosen), when assigning, and if a brain in use
  is retired under it. `ollama rm` clears the stale entries from Ollama.
- **Thinking is turned off.** Ollama Cloud plans are metered by use, and a
  caption needs no reasoning: a model Ollama marks *thinking* is asked with
  `reasoning_effort: "none"` (gpt-oss cannot stop, and thinks as little as
  it can).
- **A busy service is waited for.** Plans run only so many models at once
  (reported 1 / 3 / 10 for Free / Pro / Max). A `429` or `503` is retried
  up to three times, waiting as long as `Retry-After` says (at most a
  minute), before the brain is held back.

Only ollama.com and servers on this computer or network are asked these
questions; no other provider is sent Ollama's API calls.

What Ollama says it does with what it is sent: prompts and responses are
processed only to answer, not logged or stored, and not used for training
(its *zero data retention* policy); its privacy policy says data may be
processed in the United States.
That is a promise, not something Tessera can check — the warning is shown
for Ollama Cloud like any other service.

For search by meaning, Ollama Cloud has no embedding model; EmbeddingGemma
runs on this computer instead (above).

## Not built

- **Painting through a service.**
- **Telling a local server that forwards elsewhere** from one that does not,
  beyond Ollama's own `remote_host`.
