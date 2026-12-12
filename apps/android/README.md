# Tessera for Android

The phone app (spec §5.3) uploads the photos taken on the phone to the
owner's Tessera library. It is a small Kotlin app over the Rust core in
[`crates/tessera-mobile-ffi`](../../crates/tessera-mobile-ffi). See
[docs/phones.md](../../docs/phones.md) for how it behaves.

- **Pairing:** scan the QR code on the library's Phones screen (the Rust core
  decodes it from camera frames), or paste the code.
- **Uploading:** runs under WorkManager, by default on Wi-Fi while charging,
  every few hours and shortly after new photos are taken, or immediately from
  the app. Only photos the library does not already have are sent, newest
  first, as unmodified originals. This needs `ACCESS_MEDIA_LOCATION` and
  `setRequireOriginal`; without them Android provides copies with the
  location removed.
- **No cloud storage:** app data is excluded from backup, and the phone's key
  and paired library stay on the phone.

## Building

Requirements:

- A JDK, version 17 or later (built with Temurin 21).
- The Android SDK with platform 37 (the app compiles against 37 and targets
  36) and NDK r29.
- For the Rust core: `cargo install cargo-ndk` and
  `rustup target add aarch64-linux-android x86_64-linux-android`.

Set `sdk.dir` in `local.properties` (for example
`sdk.dir=/home/you/Android/Sdk`) or set `ANDROID_HOME`.

```sh
cd apps/android
./gradlew assembleDebug      # builds the Rust core first (build-core.sh)
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Gradle uses `JAVA_HOME`, or `java` on the `PATH`. A Java runtime without a
compiler fails with "does not provide the required capabilities:
[JAVA_COMPILER]".

The debug APK is about 38 MB, most of it the core for both ABIs. On the
emulator, run `adb emu power ac on` to simulate charging for scheduled
uploads; setting the battery state through `dumpsys` does not affect
JobScheduler.

On a device, use `adb install --no-streaming` if a plain install fails with
"splice failed: EINVAL". The app logs each pairing attempt under the tag
`Tessera` (`adb logcat -s Tessera`). If a phone cannot pair on the local
network, the computer's firewall may be blocking it; the Phones screen shows
the port to open.

### Release builds

```sh
./gradlew assembleRelease
adb install -r app/build/outputs/apk/release/app-release.apk
```

Release builds are minified with R8 and signed with the owner's key, which
is kept outside the repository. By default the build reads
`~/.config/tessera/android-signing/signing.properties`, which names a
keystore in the same folder (`storeFile`, `storePassword`, `keyAlias`,
`keyPassword`). Use `-Ptessera.signing=<path>` or `TESSERA_SIGNING` to read a
different file. Without a signing file the build produces an unsigned
`app-release-unsigned.apk`, which Android will not install.

To create a key:

```sh
keytool -genkeypair -keystore release.p12 -storetype PKCS12 -alias tessera \
  -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Tessera"
```

Back up the signing folder. Android only accepts an update signed with the
same key, so losing it means uninstalling the app and pairing again. Debug
and release builds use different keys and cannot update each other, so
uninstall one before installing the other.

`build-core.sh` cross-compiles the core into `app/src/main/jniLibs/` and
generates the Kotlin bindings in `app/src/main/java/uniffi/`. Both are
generated on every build and are not tracked in git.
