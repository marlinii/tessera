# Phones

The Tessera app on the owner's phone sends the photos they take to their
library (spec §5.3). This page is how that works and what it promises.

## Pairing

On the **Phones** screen, *Show a pairing code* makes a one-time invite and
shows it as a QR code. The app scans it — or the text is pasted — and the
phone is paired. The invite:

- works **once**, for **ten minutes**;
- carries where the library is (its hub's key and addresses, and the relay
  it can be reached through, when the owner runs one), and a secret the
  library keeps only a hash of;
- starts `TESSERAPHONE1`, so it can never be taken for an invite between two
  people's libraries (`TESSERA1`), nor one of those for a phone's.

After that the phone is known by its key alone. Every connection is
authenticated by the transport before a byte is read; a phone's word for who
it is is never taken.

A phone is **not a peer**. A peer is someone else's library and sees what is
shared with it. A phone is the owner's own and sees nothing of the library:
it can ask whether the library has a photo, and send one. That is all.

**Unpairing** (the Phones screen) stops it sending; what it sent stays.

## Sending

1. The phone hashes each photo with BLAKE3 — the library's own content hash
   — and keeps the hashes, so a photo is hashed once.
2. It asks the library which of them it has, a thousand at a time. The
   library answers from its photos, and from everything any phone has sent
   before: a photo the owner deleted is **not sent again**.
3. What the library lacks is sent in 2 MB chunks. Each chunk is written
   before it is acknowledged. A send that is cut off — the phone sleeps,
   loses Wi-Fi, is stopped by the system — goes on from the last chunk
   acknowledged.
4. The finished file is checked against its hash. A file that does not match
   is thrown away and sent again later.
5. It is kept **byte for byte** — a HEIC stays a HEIC — under the library's
   `phones/<phone>/` folder, and taken in like a file in a watched folder:
   filed, thumbnailed, and looked at by whatever brains the owner added.

A send begun and never finished is let go after 14 days.

## Where the photos are kept

Under `phones/` in the library's own folder, one folder per phone, named at
pairing (`pixel-9-a1b2c3`) and never moved.

In an **encrypted library**, `phones/` is sealed like the library's other own
folders: every photo, and every chunk still waiting, is encrypted under the
library key, and photos are named so the name says nothing. In a library that
is not encrypted, photos keep the names they had on the phone.

## How the phone finds the library

The same way another person's library does (see [sharing](sharing.md), "No
one in the middle"): directly on the same network; across the internet by the
library's key in the BitTorrent Mainline DHT, dialled directly; through the
owner's own relay when two routers will not let them meet. No server of the
project's, or of anyone's the owner did not choose, is asked anything. If
sharing is not running — no network when Tessera started — phones cannot
reach the library either, and the Phones screen says so.

## For developers

- `crates/tessera-sync`: the protocol (ALPN `tessera/phone/1`), `Desk` (the
  library's side), `PhoneLink` (the phone's side), `PhoneInvite`.
- `crates/tessera-server/src/phones.rs`: the API and how a sent photo is
  taken in. The desk is mounted on the hub's endpoint with
  `tessera_share::Hub::start_with`.
- `PhoneStore` (`tessera-core`), migration 0041 (`phone`, `phone_sent`).
- `crates/tessera-mobile-ffi` (library `tessera_mobile`): the app's core,
  for Kotlin through UniFFI — `PhoneCore` (the phone's key, its library, a
  remembered hash of every photo, `sync`), `PhotoSource` and `Progress`
  (implemented by the app), `read_qr` (the pairing code from a camera
  frame's brightness, in Rust), `is_phone_invite`. Photos cross as file
  descriptors the app detached from Android's `ParcelFileDescriptor`; the
  core needs no paths. Kept in the app's private storage: `phone.key`,
  `library.json`, `photos.json`.
- Building the core for Android (NDK r29, `cargo install cargo-ndk`,
  `rustup target add aarch64-linux-android x86_64-linux-android`):

  ```sh
  cargo ndk -t arm64-v8a -t x86_64 -P 26 build --release -p tessera-mobile-ffi
  cargo build -p tessera-mobile-ffi --lib
  cargo run -p tessera-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library target/debug/libtessera_mobile.so --language kotlin --out-dir <dir>
  ```

  The Kotlin it writes needs JNA (`net.java.dev.jna:jna`, the `aar`) and
  kotlinx-coroutines.
