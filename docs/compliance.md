# Compliance checklist

Obligations that apply to a local-first photo hub with face recognition, AI
agents and peer-to-peer sharing, and the status of each. Written on
2026-11-04 based on information available as of mid-2026. **This is not legal
advice**; a privacy lawyer and an export-control lawyer should review it
before anything is sold.

## Faces and biometrics

| | Status |
|---|---|
| Faces on the owner's own computer, with no consent step (owner's decision) | **Done** (#61) |
| Consent before any information about people leaves the computer | **Done**: `docs/faces-consent.md`, asked once |
| Ask where the owner lives; in Illinois (BIPA, no personal-use exception) faces start off until the owner confirms that obtaining consent is their responsibility | **Done**: #63, `docs/faces-illinois.md` |
| Published retention and destruction policy (BIPA §15(a)) | **Done**: `docs/biometric-policy.md`, also shown in the app |
| Retention schedule: people never named are deleted 3 years (or 1) after they were last detected | **Done**, checked every 6 hours |
| Forget one person completely, and export what is known about them | **Done**, on the person's page |
| Destruction record (dates and counts only), kept when faces are turned off | **Done** |
| Reasonable care (BIPA §15(e)): templates encrypted, whole library encrypted | **Done** (#62) |
| Never sold or used for profit (§15(c)) | Stated in the policy; also belongs in the terms of service |
| Organization mode: faces off until enabled, written releases recorded per person, only consenting people kept | **Not built** (Phase 5 enterprise). Needed for BIPA employers, Texas CUBI and Washington (commercial use), Colorado's 2025 biometric law, GDPR Art. 9 with a DPIA, and Quebec Law 25 (notify the regulator 60 days before creating a biometric database) |
| German works council approval for tools that can monitor employees; photo GPS as field worker tracking | Enterprise documentation |
| EU AI Act: no emotion recognition in the workplace, no real-time identification of employees | Keep out of organization features |

## Industry practice and case law

Checked on 2026-11-05.

- **Cloud services disable faces by location.** Ring's Familiar Faces is not
  offered in Illinois, Texas, Portland (Oregon) or Quebec, and Ring is still
  being sued (June 2026) by a visitor from Virginia whose face was scanned. A
  location restriction does not protect a company that holds the data.
- **On-device vendors enable faces everywhere.** *G.T. v. Samsung* (7th Cir.,
  7 Aug 2026, No. 25-1120): a company that provides software creating face
  templates on the user's own device does not "possess" or "collect" them
  under BIPA, which requires control over the data. *Doe (Hazlitt) v. Apple*
  (S.D. Ill., No. 3:20-cv-00421) continues (class certified June 2026, most of
  Apple's motion to end it denied 30 Sept 2026) because Photos syncs to
  Apple's servers, and encryption did not end Apple's control there.
  **For Tessera: the developers must never hold or control any library's
  data.** That means no hosted sync, backup, relay, telemetry or crash
  reporting that carries it. This line, not any setting, is what keeps the
  developers outside BIPA. It protects the developers, not the owner: BIPA's
  "private entity" includes individuals, which is the purpose of the Illinois
  gate.
- **Self-hosted open source** (Immich, PhotoPrism): faces enabled, no region
  question; whoever runs the software is responsible.
- **Business face APIs** (AWS Rekognition, Azure Face): the contract requires
  the customer to give notice and obtain consent. This is the model for
  organization mode, rather than per-region logic.
- **One privacy baseline everywhere** (Microsoft extended GDPR rights to all
  users in 2018). This is the model for GPS stripping and the right-to-image
  notice.

## Before selling

| | Status |
|---|---|
| FTC truth-in-claims (see FTC v. Everalbum, 2021): faces are on by default, so never describe them as "opt-in" | Docs checked on 2026-12-08 (the README and code comments still said "opt-in" and were corrected). The website still needs checking |
| EU Cyber Resilience Act: vulnerability reporting since 11 Sept 2026; full requirements from Dec 2027 (secure by default, support period, SBOM, CE marking) | Needs a disclosure policy, signed updates and an SBOM |
| US export controls (EAR) on encryption: published source is largely exempt; paid binaries fall under mass-market ENC with annual self-classification; no sales to embargoed countries | Needs a classification |
| AGPL core with proprietary modules: a CLA for outside contributors; a licence inventory and NOTICE file (GeoNames CC BY 4.0, SQLCipher, OpenSSL, every model and its training data) | To do |
| Trademark clearance for "Tessera" (Tessera Technologies and others) | Needs a search |
| The company's own privacy policy (website, payments, licence checks, and model downloads revealing IP addresses to Hugging Face, GitHub and OpenCV) | Needs writing |
| Payments: merchant of record for PCI, EU VAT, US sales tax and auto-renewal laws | Business setup |
| Terms of service: Illinois attestation, acceptable use (no stalking, no identifying strangers), liability | Needs writing |

## Product items

- **Location in shared photos**: **done** (#72). GPS in EXIF is "precise geolocation" (CPRA, Washington MHMDA), so every original that leaves the hub has it removed in place unless the owner keeps it for that share or space. See `docs/sharing.md`.
- **Photo files stored by Tessera** (received, mirrored, rescued, edits): **done** (#71), encrypted like the database. See `docs/security.md`.
- **Right to one's image** (Germany, France, Quebec): **done** (#73). Stated in the share form for every share that includes images, and in more detail when a share includes a person.

## Studio (Phase 5)

- EU AI Act Art. 50 (from Aug 2026): machine-readable marking of AI-generated images, implemented with C2PA.
- Deepfake and non-consensual intimate imagery laws: safeguards on composites of real people.
- Training LoRAs on people's photos requires their consent.

## Addressed by the design

There are no servers, no telemetry and nothing hosted, so the developers hold
no one's data, and most "service provider" obligations (platform takedown
laws, CSAM reporting, the EU Digital Services Act) do not apply to them. Watch
the EU's proposed scanning mandate ("chat control") in case it is extended to
peer-to-peer tools.
