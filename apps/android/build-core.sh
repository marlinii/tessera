#!/usr/bin/env bash
# Build the Rust core (crates/tessera-mobile-ffi) for Android and write its
# Kotlin bindings where the app's build finds them. Run by Gradle before
# every build; run by hand to check the core alone.
#
# Needs: the Android NDK (ANDROID_NDK_HOME, or the newest under the SDK),
# `cargo install cargo-ndk`, and
# `rustup target add aarch64-linux-android x86_64-linux-android`.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  ANDROID_NDK_HOME="$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1)"
fi
export ANDROID_NDK_HOME

cd "$repo"
cargo ndk -t arm64-v8a -t x86_64 -P 26 -o "$here/app/src/main/jniLibs" \
  build --release -p tessera-mobile-ffi
# The bindings are read from a build for this machine: the same interface.
cargo build -p tessera-mobile-ffi --lib
cargo run -q -p tessera-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libtessera_mobile.so --language kotlin \
  --no-format --out-dir "$here/app/src/main/java"
