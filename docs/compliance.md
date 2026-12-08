# Compliance checklist

What a local-first photo hub with face recognition, AI agents and peer-to-peer
sharing has to answer to, and where each stands. Written 2026-11-04 from what
was known by mid-2026 — **not legal advice**; have a privacy lawyer and an
export-control lawyer check it before selling.

## Faces and biometrics

| | Status |
|---|---|
| Faces on the owner's own computer, no consent step (owner's call) | **Done** — #61 |
| Consent before anything about people leaves the computer | **Done** — `docs/faces-consent.md`, asked once |
| Ask where the owner lives; Illinois (BIPA, no personal-use exception) starts off until the owner confirms consent is theirs to get | **Done** — #63, `docs/faces-illinois.md` |
| Published retention and destruction policy (BIPA §15(a)) | **Done** — `docs/biometric-policy.md`, also in the app |
| Retention schedule: people never named destroyed 3 years (or 1) after last found | **Done** — every 6 hours |
| Forget one person completely; export what is known of them | **Done** — on their page |
| Record of destruction (dates and counts only), kept through faces-off | **Done** |
| Reasonable care (BIPA §15(e)) — templates encrypted, whole library encrypted | **Done** — #62 |
| Never sold or used to profit (§15(c)) | Policy says so; also belongs in the terms of service |
| Organisation mode: faces off until enabled, per-person written releases recorded, only consenting people kept | **Not built** — Phase 5 enterprise. Needed for BIPA employers, Texas CUBI and Washington (commercial use), Colorado's 2025 biometric law, GDPR Art. 9 + DPIA, Quebec Law 25 (notify the regulator 60 days before a biometric database) |
| German works-council approval for tools that can monitor employees; photo GPS as field-worker tracking | Enterprise documentation |
| EU AI Act: no workplace emotion recognition, no identifying employees in real time | Keep out of org features |

## How others handle it, and what the courts have said

Checked 2026-11-05.

- **Cloud services switch faces off by place.** Ring's Familiar Faces is not
  offered in Illinois, Texas, Portland (Oregon) or Quebec, and Ring is still
  being sued (June 2026) by a visitor from Virginia whose face was scanned. A
  location gate does not protect a company that holds the data.
- **On-device makers leave faces on everywhere.** *G.T. v. Samsung* (7th Cir.,
  7 Aug 2026, No. 25-1120): a company that supplies software making face
  templates on the user's own device does not "possess" or "collect" them
  under BIPA; that takes control over the data. *Doe (Hazlitt) v. Apple*
  (S.D. Ill., No. 3:20-cv-00421) goes on (class certified June 2026, most of
  Apple's bid to end it denied 30 Sept 2026) because Photos syncs to Apple's
  servers, and encrypting it did not end Apple's control there.
  **For Tessera: the makers must never hold or control any library's data.**
  That means no hosted sync, backup, relay, telemetry or crash report that
  carries it. That line, not any setting, is what keeps the makers outside
  BIPA. It protects the makers, not the owner: BIPA's "private entity"
  includes individuals, which is what the Illinois gate is for.
- **Self-hosted open source** (Immich, PhotoPrism): faces on, no region
  question; whoever runs it is responsible.
- **Face APIs for businesses** (AWS Rekognition, Azure Face): the contract
  makes the customer give notice and get consent. This is the model for
  organisation mode, not per-region logic.
- **One baseline everywhere** for privacy rights (Microsoft extended GDPR
  rights to every user in 2018). This is the model for GPS stripping and the
  right-to-image note.

## Before selling anything

| | Status |
|---|---|
| FTC truth-in-claims (cf. FTC v. Everalbum, 2021): faces are on by default — never say "opt-in" | Docs checked 2026-12-08 (the README and code comments still said "opt-in"; corrected). The website is still to check |
| EU Cyber Resilience Act: vulnerability reporting since 11 Sept 2026; full rules Dec 2027 (secure by default, update period, SBOM, CE marking) | Needs a disclosure policy, signed updates, an SBOM |
| US export controls (EAR) on encryption: published source largely exempt; paid binaries under mass-market ENC, annual self-classification; no sales to embargoed countries | Needs a classification |
| AGPL core + proprietary modules: a CLA for outside contributors; licence inventory and NOTICE file (GeoNames CC BY 4.0, SQLCipher, OpenSSL, every model and its training data) | Needs doing |
| Trademark clearance for "Tessera" (Tessera Technologies, others) | Needs a search |
| The company's own privacy policy (website, payments, licence checks, model downloads revealing IP addresses to Hugging Face, GitHub, OpenCV) | Needs writing |
| Payments: merchant of record for PCI, EU VAT, US sales tax, auto-renewal laws | Business setup |
| Terms of service: Illinois attestation, acceptable use (no stalking, no identifying strangers), liability | Needs writing |

## In the product, still to do

- **Location in shared photos** — **done** (#72): GPS in EXIF is "precise geolocation" (CPRA, Washington MHMDA); every original that leaves has it removed in place unless the owner keeps it for that share or space — `docs/sharing.md`.
- **Photo files Tessera stores itself** (received, mirrored, rescued, edits) — **done** (#71): sealed like the database — `docs/security.md`.
- **Right to one's image** (Germany, France, Quebec) — **done** (#73): said in the share form for every share that carries pictures, and more fully when a share takes someone in.

## When Studio ships (Phase 5)

- EU AI Act Art. 50 (from Aug 2026): machine-readable marking of AI-generated images — C2PA.
- Deepfake and non-consensual intimate imagery laws: guardrails on composites of real people.
- Training LoRAs on people's photos: their consent.

## Already answered by the design

No servers, no telemetry, nothing hosted: the makers hold no one's data, so most
"service provider" duties — platform takedown laws, CSAM reporting, the EU
Digital Services Act — do not reach them. Watch the EU's proposed scanning
mandate ("chat control") in case it ever reaches peer-to-peer tools.
