# Tessera for Android

The phone app (spec §5.3): it sends the photos you take to your Tessera
library. A thin Kotlin shell over the Rust core in
[`crates/tessera-mobile-ffi`](../../crates/tessera-mobile-ffi) — see
[docs/phones.md](../../docs/phones.md) for what it promises.

- **Pairing:** scan the code on the library's Phones screen (read by the
  Rust core from the camera's frames), or paste it.
- **Sending:** WorkManager, on Wi-Fi while charging by default, every few
  hours and soon after new photos are taken; or now, from the app. Only what
  the library lacks, newest first, originals byte for byte
  (`ACCESS_MEDIA_LOCATION` + `setRequireOriginal`, or Android hands over
  copies without the location).
- **Nothing in the cloud:** no backup of the app's data; the phone's key and
  its library stay on the phone.

## Building

Needs a JDK (17 or later; built with Temurin 21), the Android SDK
(platform 37 — the app compiles against 37 and targets 36) and NDK (r29),
and, for the core: `cargo install cargo-ndk` and
`rustup target add aarch64-linux-android x86_64-linux-android`. Point
`local.properties` at the SDK (`sdk.dir=/home/you/Android/Sdk`) or set
`ANDROID_HOME`.

```sh
cd apps/android
./gradlew assembleDebug      # builds the core first (build-core.sh)
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Gradle runs on `JAVA_HOME` (or the `java` on the path); a Java runtime
without a compiler fails with "does not provide the required capabilities:
[JAVA_COMPILER]".

The debug APK is about 38 MB: the core for both ABIs. On the emulator,
`adb emu power ac on` makes it "charging" for the scheduled sends (setting
the battery through `dumpsys` does not reach JobScheduler).

On a device, `adb install --no-streaming` when a plain install fails with
"splice failed: EINVAL". The app logs how each pairing went under the tag
`Tessera` (`adb logcat -s Tessera`). A phone that cannot pair at home may
be kept out by the computer’s firewall: see the Phones screen.

`build-core.sh` cross-compiles the core into `app/src/main/jniLibs/` and
writes its Kotlin bindings into `app/src/main/java/uniffi/`; both are
generated every build and not kept in git.
