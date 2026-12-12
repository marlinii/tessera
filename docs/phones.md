# Phones

The Tessera app on the owner's phone uploads the photos taken on it to the
owner's library (spec §5.3). This document describes how pairing, uploading
and connectivity work.

## Pairing

On the **Phones** screen, *Show a pairing code* creates a one-time invite and
displays it as a QR code. The app scans it, or the text is pasted, and the
phone is paired. The invite:

- can be used **once**, within **ten minutes**;
- contains the library's location (its hub key and addresses, plus its relay
  if the owner runs one) and a secret, of which the library stores only a
  hash;
- starts with `TESSERAPHONE1`, so it cannot be confused with an invite
  between two libraries (`TESSERA1`), or the other way round;
- is about 250 characters (a compact binary encoding in base32), so the QR
  code stays readable from a screen by any phone camera, even when the
  computer has a dozen network addresses (Wi-Fi, VPN, container bridges).

After pairing the phone is identified by its key only. The transport
authenticates every connection before any data is read, and the phone's own
claims about its identity are never trusted.

A phone is **not a peer**. A peer is another person's library and sees what is
shared with it. A phone belongs to the owner and sees nothing in the library:
it can only ask whether the library has a photo, and upload one.

**Unpairing** (on the Phones screen) stops uploads. Photos already uploaded
are kept.

## Uploading

1. The phone hashes each photo with BLAKE3, the library's content hash, and
   caches the hashes so each photo is hashed once.
2. It asks the library which hashes it already has, a thousand at a time. The
   library checks its photos and everything any phone has uploaded before, so
   a photo the owner deleted is **not uploaded again**.
3. Missing photos are sent in 2 MB chunks. Each chunk is written to disk
   before it is acknowledged. An interrupted upload (the phone sleeps, loses
   Wi-Fi, or the system stops the app) resumes from the last acknowledged
   chunk.
4. The completed file is checked against its hash. A file that does not match
   is discarded and uploaded again later.
5. The file is stored **unmodified** (a HEIC stays a HEIC) in the library's
   `phones/<phone>/` folder and imported like a file in a watched folder:
   indexed, thumbnailed and processed by the providers the owner has added.

Uploads that are started but never finished are discarded after 14 days.

## Storage

Uploaded photos are stored under `phones/` in the library's folder, with one
folder per phone, named at pairing (for example `pixel-9-a1b2c3`) and never
renamed.

In an **encrypted library**, `phones/` is sealed like the library's other
internal folders: every photo and every pending chunk is encrypted with the
library key, and file names reveal nothing. In an unencrypted library, photos
keep their original file names.

## Connecting to the library

The phone finds the library the same way another library does (see "No one in
the middle" in [sharing](sharing.md)), using what it stored from the invite:

- **On the local network**, directly: at the addresses in the invite, and by
  mDNS (the app holds Android's multicast lock while uploading). The library
  uses the **same port on every start** (stored in `hub.port` in the library
  folder), so the addresses remain valid across restarts even on networks
  that block the multicast traffic mDNS needs.
- **Elsewhere**, through the owner's relay if they run one. Without a relay,
  a phone away from home waits until it is back on the local network.

The phone only makes outgoing connections and never accepts incoming ones, so
it publishes nothing: it looks up the library in the DHT and over mDNS, but
does not publish a DHT record or announce itself on the local network
(`tessera_relay::bind_dialler`).

No server run by the project, or by anyone the owner did not choose, is
contacted. If sharing is not running (for example, there was no network when
Tessera started), phones cannot reach the library either, and the Phones
screen says so.

**Firewalls.** A firewall on the library's computer that drops unsolicited
traffic blocks phones even on the local network, because the phone initiates
the connection. ufw, enabled by default on many Linux desktops, does this.
The library's UDP port must be allowed. The Phones screen and Tessera's
startup message show the port and, for ufw, the command
(`sudo ufw allow <port>/udp comment Tessera`). Since the port does not change
between restarts (`hub.port`), this only needs to be done once. macOS and
Windows prompt the owner the first time Tessera listens.

## The app

The app is in `apps/android` (see its README). It pairs by scanning or
pasting the code, and uploads on Wi-Fi while charging by default: every six
hours, and about a minute after new photos appear (using Android's content
trigger) once those conditions are met. Uploads can also be started manually.
It requests "location in photos" (`ACCESS_MEDIA_LOCATION`). Without it,
Android provides copies with the location removed; with it, photos are
uploaded unmodified, including location. The app's data is excluded from
cloud backup.

With **Select photos** (Android 14 and later), only the selected photos are
uploaded. Photos taken later are not visible to the app until more are
selected in the system settings, and the app explains this.

"While charging" is Android's definition. When connected to a computer's USB
port at full charge, a phone may not count as charging, so an upload waiting
for that condition waits for a wall charger (observed on the test tablet).

### Testing so far

On the Android 36 emulator against a live library: pairing by pasting, the
permission prompts, uploading (unmodified, GPS intact, a 12 MB photo in six
chunks), uploading again after the library restarted, unpairing and pairing
again (nothing uploaded twice), and the automatic upload when a new photo
appears while the device is plugged in. The scanner's frame handling was
checked with the emulator camera, and decoding a code from a camera frame is
covered by Rust tests.

On a Samsung Galaxy Tab S2 (LineageOS 22.2, Android 15) over home Wi-Fi:
pairing by pasting in about a second once the computer's firewall allowed
the library's port; "Select photos" uploading only the selected photos; five
photos uploaded unmodified with GPS, including a 5.5 MB photo in three
chunks; nothing uploaded twice after unpairing, reinstalling and pairing
again; and the automatic upload a minute after a new photo appeared (with
"while charging" turned off, as above).

Not yet tested on a physical device: QR scanning (that build has no working
camera, so the app offers pasting), mDNS on real Wi-Fi, and Doze.

## For developers

- `crates/tessera-sync`: the protocol (ALPN `tessera/phone/1`), `Desk` (the
  library side), `PhoneLink` (the phone side) and `PhoneInvite`.
- `crates/tessera-server/src/phones.rs`: the API and the import of uploaded
  photos. The desk is mounted on the hub's endpoint with
  `tessera_share::Hub::start_with`.
- `PhoneStore` (`tessera-core`) and migration 0041 (`phone`, `phone_sent`).
- `crates/tessera-mobile-ffi` (library `tessera_mobile`): the app's core,
  exposed to Kotlin through UniFFI. It provides `PhoneCore` (the phone's key,
  its paired library, a cache of photo hashes, and `sync`), `PhotoSource` and
  `Progress` (implemented by the app), `read_qr` (decodes the pairing code
  from a camera frame's luminance, in Rust) and `is_phone_invite`. Photos are
  passed as file descriptors detached from Android's `ParcelFileDescriptor`,
  so the core needs no paths. It stores `phone.key`, `library.json` and
  `photos.json` in the app's private storage.
- Building the core for Android (NDK r29, `cargo install cargo-ndk`,
  `rustup target add aarch64-linux-android x86_64-linux-android`):

  ```sh
  cargo ndk -t arm64-v8a -t x86_64 -P 26 build --release -p tessera-mobile-ffi
  cargo build -p tessera-mobile-ffi --lib
  cargo run -p tessera-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library target/debug/libtessera_mobile.so --language kotlin --out-dir <dir>
  ```

  The generated Kotlin needs JNA (`net.java.dev.jna:jna`, the `aar`) and
  kotlinx-coroutines. `apps/android/build-core.sh` runs all of this before
  every Gradle build.
- Error messages are passed to Kotlin in a field named `why`, because a field
  named `message` conflicts with Kotlin's `Throwable.message`.
