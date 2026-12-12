# Brains

Tessera does not include any AI models and never downloads one on its own.
Every model-based capability is off until the owner adds a provider, called a
**brain**, for it:

| Capability | Function | Provided by |
|---|---|---|
| Descriptions | One or two sentences describing a photo | A local model or a service |
| Text recognition | Signs, tags and documents, made searchable | A local model or a service |
| Tags | Objects in a photo, from a fixed vocabulary | A local model or a service |
| Semantic search | Queries like "a red truck at a job site" | A local model (over images) or a service (over each photo's text) |
| Faces | Detecting faces and distinguishing people | A local model only, never a service |
| Painted styles | Studio redrawing a photo as watercolor, oil or pencil | A local model |

Everything else works without any brain: the timeline, places from GPS,
albums, vaults, quality and color analysis, burst selection, sharing,
exports, receipts and Studio's plain styles.

Owner's decision (2026-11-16): the owner may use a local or hosted model for
any capability, but using anything other than a local model, especially for
vaults, must be preceded by a prominent warning that photos will leave the
computer.

## Kinds of brain

**Local models** are models Tessera can run on this computer. The Brains
screen lists them with publisher, size and licence. If the files are already
on disk (`present`, which only checks the disk), the owner can choose *Use
it*. Otherwise *Get it…* asks for confirmation, showing the size, publisher
and licence, and only after *Yes* downloads the files from the publisher
(never from the project) and checks them against pinned SHA-256 hashes. At
startup, a local brain whose files are missing is marked as missing and
skipped.

| Model | Capability | Size | Licence |
|---|---|---|---|
| Moondream 2 | Descriptions | 1.6 GB | Apache-2.0 |
| ocrs | Text recognition | 20 MB | see ocrs-models |
| CLIP ViT-B/32 | Semantic search, tags | 600 MB | MIT |
| YuNet + SFace | Faces | 39 MB | MIT / Apache-2.0 |
| Stable Diffusion 1.5, with inpainting | Painted styles and painted expand | 3.8 GB | CreativeML OpenRAIL-M |

Builds include only the code for these models (`--features
clip,ocr,moondream,faces,studio`, the package default), never the weights.

**Services** are model servers the owner connects, using one of two APIs:
OpenAI-compatible `…/chat/completions` (OpenAI, llama.cpp's `llama-server`,
LM Studio, Ollama, vLLM and most hosts) or Anthropic's `/v1/messages`. The
owner provides an address, a model name and, if required, a key. Keys are
stored in the system keychain ("Tessera brain keys"), never in the library.
*Test it* sends the service a generated test image (red on one side, blue on
the other), never one of the owner's photos.

## Signing in to a provider

The Brains screen lists every provider defined in
`tessera-ai/src/providers.rs`: llama.cpp, LM Studio, Ollama and Jan on this
computer; Anthropic, OpenAI, Google (Gemini), xAI, Mistral, Groq, OpenRouter,
Together, Fireworks, DeepInfra, Hugging Face, NVIDIA, Cohere, Perplexity,
Cerebras, SambaNova, Novita, Nebius, Alibaba (Qwen), Moonshot (Kimi), Z.ai
(GLM), DeepSeek, Ollama Cloud, Azure OpenAI / Foundry and Amazon Bedrock.
Any other provider can be added by address with either API. A provider entry
is only an address, an API type and a link to where keys are created, so an
unlisted provider can still be used.

**Sign in** sends the key only to the provider (`POST /api/brains/sign-in`)
to request the list of models the key can use, and the owner picks one. The
key is stored in the system keychain only when the brain is added. How much
signing in can verify depends on the provider, and the screen says which
case applies:

- most providers reject an invalid key (tested with a fake key: OpenAI and
  Anthropic return 401, Google returns 400);
- seven providers return their model list without authentication
  (OpenRouter, DeepInfra, Hugging Face, NVIDIA, SambaNova, Novita, Ollama
  Cloud), so the list does not prove the key is valid. Tessera detects this
  by repeating the request without the key and reports the key as unverified
  until *Test it* succeeds;
- Perplexity and Bedrock do not list models, so the owner enters the model
  name.

Every address was checked on 2026-11-16 (without a key: 401 or 403, a public
model list, or, for the two without a list, a response from the chat
endpoint). None has been used with a real key: **only the local
llama-server has described a photo so far.** A model without vision support
fails *Test it*, which is the purpose of that check.

### Subscriptions instead of API keys

An owner on a paid plan has no API key, and providers generally do not allow
third-party programs to sign in with a plan. Findings as of 2026-11-16, from
press and forum reports (the providers' current terms are authoritative):

- **Anthropic** blocks Claude plan sign-ins outside its own apps (enforced
  since early 2026). Its Claude Code app run headless (`claude -p`) is
  allowed and, reportedly since mid-2026, is billed against a separate
  monthly credit for programmatic use rather than the plan's main allowance.
- **OpenAI**'s "Sign in with ChatGPT" is a partner program that Tessera would
  have to be accepted into. Its Codex app runs with a ChatGPT sign-in; the
  documentation recommends an API key for programs but does not forbid this.
- **Google** forbids other software from using a Gemini CLI sign-in and has
  suspended accounts for doing so. **Tessera deliberately offers no Gemini
  subscription route**; use a Gemini API key.
- **Ollama**: after `ollama signin`, its cloud models work through the
  Ollama brain as before (see [Ollama Cloud](#ollama-cloud)).

A subscription brain therefore runs the provider's **own app** under
Tessera's control (`tessera-ai/src/apps.rs`): *Claude plan, through Claude
Code* and *ChatGPT plan, through Codex*. Three rules apply (owner's decision,
2026-11-16: sign in from within Tessera, for Tessera only, and the model sees
only what Tessera allows):

1. **Separate sign-in for Tessera.** Each app runs with a private home
   directory in the library folder (`brain-apps/<app>`, owner-only, via
   `CLAUDE_CONFIG_DIR` or `CODEX_HOME`). *Sign in with your plan* on the
   Brains screen starts the app's own sign-in flow there and relays its
   output: for Codex, OpenAI's page and a one-time code; for Claude Code,
   Anthropic's page and a field for the returned code. The owner signs in
   with the provider in a browser. Tessera never sees a password, and the
   token stays in the app's private home. An existing sign-in the owner uses
   with the same app for other work is not used or modified, and *Sign out
   here* removes only Tessera's.
2. **The model sees one image.** Each request runs the app inside an
   operating-system sandbox (`apps::confined`, using bubblewrap). Only the
   system programs, the app, its private home and a temporary folder holding
   the single image are visible, and the folder is removed afterwards. The
   owner's home directory, photos and library are not accessible, whatever
   instructions text in an image might contain. Claude Code is additionally
   limited to the `Read` tool and that one file. Without bubblewrap (on
   platforms other than Linux), Codex is refused and Claude Code relies on
   its own tool restriction only.
3. **Photos are sent to the provider**, as with a key: the brain is
   classified as on the internet, the warning applies, and every photo sent
   is recorded.

Which allowance a request uses and what it costs is determined by the
provider. Processing a whole library through a plan can use up a month's
allowance, and the screen says so before the brain is added.

During development, the sandbox's own test caught the first version exposing
the entire file system: with Node installed system-wide, the app's
installation directory resolved to `/`. An installation directory must now
be a Node tree that actually contains the program, and is never the root.

Tested with the real apps (Claude Code 2.1.325, Codex 0.130): both start
inside the sandbox and see only an empty private home; starting sign-in from
Tessera returns Codex's page and code and Claude Code's page; adding a brain
before signing in is refused; cancelling leaves no process behind (each
sign-in runs in its own process group, because Codex's helper outlived a
plain kill); and the owner's own sign-ins in both apps were unaffected.
**Completing a sign-in from the Brains screen has not been tested yet**,
since that requires the owner in a browser.

A real request on 2026-11-16, with the owner's permission, using the
sign-ins already on this machine and the same sandbox (`examples/apps_ask`):
**Claude Code answered the test card ("Red (left) and blue (right).") in
5.9 s.** Codex failed: its ChatGPT sign-in had expired months earlier,
although `codex login status` still reported "Logged in" (it only checks
that the credentials file exists). For Codex, "signed in" therefore means
"has stored credentials". An expired sign-in is detected on the first
request and reported as such (`apps::why`) instead of the app's first line
of output. No Codex answer has been observed yet.

Not built: OpenAI's partner sign-in, and Google Vertex AI, which uses a
Google Cloud account rather than a key.

## Where a brain runs

Each service brain is classified when it is added (`service::locate`):

- **this computer**: a loopback address with no sign of forwarding;
- **local network**: a private address (`192.168.…`, `10.…`, `.local`);
- **internet**: anything else.

A local address does not guarantee that photos stay on the computer.
**Ollama serves its cloud models on `localhost` but runs them on Ollama's
servers.** When the local server is Ollama, Tessera queries `/api/tags` for
the model, and a model with a `remote_host` is classified as on the internet
at that host, for example *ollama.com (through Ollama on this computer)*. On
the development machine, every installed Ollama model was a `-cloud` model.

A local program could still forward photos without indicating it. Tessera
can only classify a server by what it can observe, and the Brains screen
shows where it placed each one.

## The warning

A brain that is not on this computer can only be assigned a capability after
the owner accepts `CLOUD_WARNING` (`tessera-core/src/ai_brain.rs`), shown as a
dialog that cannot be dismissed as acceptance. It states:

- what is sent (the image and everything visible in it, including printed
  addresses and coordinates) and what is not (file name, location, date and
  camera details, since the image is re-encoded from its pixels at most
  1568 px);
- that once sent, retention, access, training use and applicable law are
  determined by the destination, not Tessera, and a photo cannot be
  recalled;
- that it applies to the whole library and every photo added later, with the
  number of photos that would be sent now;
- three checkboxes, all unchecked by default: **sensitive photos,
  screenshots and documents**; **photos in vaults** (only while the vault is
  unlocked); and *I understand*, without which the confirm button stays
  disabled.

The server enforces this as well as the interface: `PUT /api/brains/assign`
for a brain not on this computer is refused unless it includes the current
warning's version (a hash of its text, so any change to the wording
invalidates earlier acceptances).

## What a remote brain receives

The work queues for each capability are filtered by reach
(`SqliteStore::reach_sql`), so photos that are held back are not counted as
pending anywhere:

- **Sensitive unchecked.** Photos marked sensitive are excluded, as are
  screenshots and documents, because whether one contains a conversation or
  a passport is only known after it has been read. Nothing is sent before
  the local appearance pass has classified it.
- **Vaults unchecked.** Nothing in a vault is sent. When checked, only photos
  in unlocked vaults are sent, the same rule as sharing a vault.

A brain on this computer receives everything.

## The record

Every photo sent to a brain off this computer is recorded at the time it is
sent (`ai_send`, migration 0039), with the brain's name at the time, its
location, the capability and the time. The Brains screen shows totals, a
photo's panel lists each time it was sent, and the header shows *☁ photos
leave this computer* on every screen while any capability uses a remote
brain. Removing a brain stops it and deletes its key; its results and the
record of what it was sent are kept.

## Prompts

- Descriptions: one or two plain sentences about what is visible, without
  guessing anyone's identity.
- Text: every legible line, exactly as written, or `NONE`.
- Tags: chosen only from the same 132-label vocabulary as the local tagger,
  so labels like "utility pole" and "power lines" still classify a work day
  as a job.

A reasoning model's `<think>` block is removed. A refusal
(`stop_reason: "refusal"` or `finish_reason: "content_filter"`) is recorded as
an empty result so the photo is not requested repeatedly. After any other
failure the brain is paused for a minute before the next request, and the
screen shows the reason.

Anthropic requests use API version `2026-10-21`, `effort: low` on models that
support it, and the service's fallback model when one declines
(`fallbacks: "default"`, same service and destination) on models that support
that. The suggested model is `claude-opus-5-5`; the owner can enter any model.

## Measurements

A local vision model, Qwen3.6-35B-A3B with its vision projector under
`llama-server` on `127.0.0.1:8080`, used as a service brain on one real pole
photo:

- test card: "Red and blue" (12 s);
- description: *"A tall wooden utility pole stands vertically on the right
  side, paired with a shorter pole to the left, surrounded by dense green
  trees and bushes under a bright blue sky…"* (136 s);
- text: `MAW` / `Index number: 322` / `Jul 1, 2026 10:13:44 AM` /
  `38.77659235 -90.21287411` / `11345 Cadigan Drive` / `St. Louis County` /
  `Missouri`, including the overlay line that ocrs had read as "naexnum"
  (103 s);
- tags: utility pole, power lines, tree, clear blue sky, map (314 s, due to
  the long vocabulary prompt and the model's reasoning).

It is slow on a CPU, but reads the overlay text better than the previously
bundled OCR model.

## Semantic search through a service

No provider API embeds images and text in a shared space, so a service cannot
search images directly. Most providers do offer text embeddings, so a search
brain that is a service works on a **text summary of each photo**
(`tessera-ai/src/words.rs`): its description, tags, recognized text, place and
month, never a path or file name. "A red truck at a job site" finds the photo
whose description says so, and a photo without a description is found by
place and date only.

- It requires an **embedding model** (OpenAI-compatible `/embeddings`), which
  is a different model from a vision model, so it is a second brain at the
  same provider. *Test it* checks both modes and reports which the model
  supports. Anthropic-API and subscription brains do not provide embeddings
  and are not offered for search.
- Only text is sent. For a remote brain the warning says so, the same
  checkboxes exclude sensitive photos and vaults, and each photo whose text
  was sent is recorded.
- When a photo's text changes (a description arrives or a tag is added), its
  vector is dropped (`reindex_fts`) and recomputed.

One key serves every brain at the same provider: adding a second brain at an
address that already has a key reuses it, and the key is deleted only when
the last brain using it is removed.

**Measured on 2026-11-17** with Google's **EmbeddingGemma** (622 MB) in
Ollama on this computer as the search brain (classified as on this computer,
so no warning and nothing sent), over six pole photos described by the local
vision model (llama-server, about three minutes per photo). Every query
returned the correct photo first, although none repeats the words of its
description:

| Query | First result | Its description |
|---|---|---|
| "a truck parked by a house" | #6 | "a white pickup truck is parked near a house" |
| "pickup in the background" | #6 | (same) |
| "transformer on a pole in a yard" | #6 | "a pole with a transformer … in a grassy yard" |
| "a pair of poles next to each other" | #3 | "two tall wooden utility poles" |
| "grey overcast day" | #5 | "against a cloudy sky" |
| "roof of a building behind leaves" | #5 | "foliage … partially covering the shingled roof" |
| "Woodhaven Avenue" | #1 | the address in the overlay |
| "photo taken in Ferguson" | #2 | its place |

*Test it* identified it as an embedding model (768 dimensions), and sign-in
listed it among Ollama's 40 models. For owners with Ollama, this is the
recommended search brain: `ollama pull embeddinggemma`.

Ollama Cloud offers no embedding model (its public catalog of 24 models was
checked); Google's models there (Gemma, Gemini Flash) are chat models.

## Ollama Cloud

Ollama runs its larger models on its own servers, reachable in two ways, and
Tessera supports both (checked against Ollama's documentation and live API on
2026-11-18):

- **Through Ollama on this computer** (recommended). Run `ollama signin` once;
  models tagged `…-cloud` or `…:cloud` are then served on `localhost`,
  authenticated with the local installation's key. Tessera stores no key for
  them and classifies them as on the internet at ollama.com (see
  [Where a brain runs](#where-a-brain-runs)).
- **Directly with an API key** (*Ollama Cloud* in the list):
  `https://ollama.com/v1` with `Authorization: Bearer`. Create a key used only
  by Tessera, and revoke it when the brain is removed, since Ollama keys do
  not expire. Model names have no `-cloud` suffix here (`gemma4:31b`).

In both cases Tessera queries Ollama's `/api/show` for each model, sending
only the model name, and acts on the response (`service::ollama_model`):

- **Only vision models receive photos.** Most of Ollama's cloud catalog is
  text only (GLM 5.2/5.3, DeepSeek V4 Pro, Nemotron, gpt-oss). The model list
  marks each model as *sees pictures*, *search by meaning*, *text only* or
  *retired*, and assigning a text-only model to descriptions, text or tags is
  refused, rather than letting it answer about an image it never received.
- **Retired models are reported.** Ollama retires cloud models as newer ones
  arrive (24 served on 2026-11-18, dozens retired since June). A retired
  model returns `410 Gone` with its replacement, for example *"glm-5 was
  retired on July 15, 2026. Try glm-5.3-flash:cloud."* That message is shown
  in the list (where the model cannot be selected), when assigning, and when
  a brain in use is retired. `ollama rm` removes stale entries from Ollama.
- **Reasoning is disabled.** Ollama Cloud plans are metered, and captions do
  not need reasoning, so a model Ollama marks as *thinking* is called with
  `reasoning_effort: "none"` (gpt-oss cannot disable it and uses the minimum).
- **Rate limits are respected.** Plans limit concurrent models (reportedly 1,
  3 and 10 for Free, Pro and Max). A `429` or `503` is retried up to three
  times, waiting as long as `Retry-After` specifies (at most a minute),
  before the brain is paused.

These queries are only sent to ollama.com and to servers on this computer or
the local network; no other provider receives Ollama API calls.

Ollama states that prompts and responses are processed only to produce the
answer, are not logged or stored, and are not used for training (its *zero
data retention* policy), and its privacy policy says data may be processed in
the United States. Tessera cannot verify this, so the warning is shown for
Ollama Cloud as for any other service.

Since Ollama Cloud has no embedding model, use EmbeddingGemma on this
computer for semantic search (see above).

## Not built

- **Painted styles through a service.**
- **Detecting a local server that forwards elsewhere**, other than through
  Ollama's own `remote_host`.
