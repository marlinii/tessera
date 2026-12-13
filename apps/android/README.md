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
- For the Rust core: rustup and `cargo install cargo-ndk`. The core is built
  with the Rust version named in `rust-toolchain.toml` in this folder, not
  the workspace's; `rustup toolchain install` here installs it with both
  Android targets.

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

### Versions

Each release raises `versionCode` by one and sets `versionName` in
`app/build.gradle.kts`, and adds its release notes as
`fastlane/metadata/android/en-US/changelogs/<versionCode>.txt` at the root of
the repository. The same folder holds the store listing (title, short and
full description, icon) that F-Droid shows. It is read from the release's tag,
so changes to it appear with the next release.

### Reproducible builds

A release APK is identical, byte for byte, wherever it is built, as long as
the tools are the same: the Rust version in `rust-toolchain.toml`, NDK r29
(`ndkVersion`), the Gradle version in the wrapper, and the dependency versions
in `Cargo.lock` and the Gradle files. Several things make that possible:

- `build-core.sh` records dependency sources under `/cargo` and the checkout
  under `/tessera`, instead of the paths on the machine that built it.
- The APK carries no dependency info block (`dependenciesInfo`).
- Gradle passes the NDK it uses to `build-core.sh`.

This was checked on 2026-12-13 with two unsigned builds of the same commit.
One was built in this checkout. The other was built in a fresh clone
elsewhere, with its own empty cargo home and target directory. The two APKs
were identical, and so was the signed release once its APK Signing Block
was removed, which is the comparison F-Droid makes.

### Publishing on F-Droid

[`tools/package/fdroid/app.tessera.phone.yml`](../../tools/package/fdroid/app.tessera.phone.yml)
is the build recipe for F-Droid's main repository, in the format of
[fdroiddata](https://gitlab.com/fdroid/fdroiddata). F-Droid builds each tagged
release from source on its own servers and compares the result with the signed
APK on the release page. If they match apart from the signature, F-Droid
distributes the owner's signed APK, so a copy installed from F-Droid and one
installed from the release page can update each other.

To release:

1. Set the version and add the release notes (see Versions).
2. Tag the commit `android-v<versionName>` and push the tag.
3. Build the signed APK from the tag and attach it to the tag's release on
   GitHub as `tessera-<versionName>.apk`.

F-Droid's update checker finds new tags by the pattern in the recipe and
builds them.

Before the first submission, the repository must be public, since F-Droid
only builds published source. The recipe is then submitted as a merge
request to fdroiddata, where it becomes `metadata/app.tessera.phone.yml`.
