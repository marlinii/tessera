#!/usr/bin/env bash
# Build the Rust core (crates/tessera-mobile-ffi) for Android and write its
# Kotlin bindings where the app's build finds them. Run by Gradle before
# every build; run by hand to check the core alone.
#
# Needs: the Android NDK (ANDROID_NDK_HOME, which Gradle sets to the one
# named by ndkVersion; by hand, the newest under the SDK), rustup, and
# `cargo install cargo-ndk`. rustup installs the Rust version named in
# rust-toolchain.toml here, with its Android targets.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  ANDROID_NDK_HOME="$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1)"
fi
export ANDROID_NDK_HOME

# Gradle started from a desktop launcher or an IDE often lacks the user's
# shell PATH.
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
if ! command -v cargo > /dev/null; then
  PATH="$cargo_home/bin:$PATH"
fi

# From this directory, so rustup uses this app's rust-toolchain.toml.
cd "$here"
manifest="$repo/Cargo.toml"
target="${CARGO_TARGET_DIR:-$repo/target}"
# The library must not depend on where it was built, so that F-Droid's
# build of a release matches the published one byte for byte. Dependency
# sources are recorded under /cargo instead of this machine's cargo home,
# and the checkout under /tessera. Set for this build only, so ordinary
# builds on this machine keep their cache.
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo"$'\x1f'"--remap-path-prefix=$repo=/tessera" \
  cargo ndk -t arm64-v8a -t x86_64 -P 26 build --release --locked \
  --manifest-path "$manifest" -p tessera-mobile-ffi
# Only the core: it carries everything it uses. (cargo-ndk's own -o would
# also copy the shared libraries some dependencies build, unused here.)
jni="$here/app/src/main/jniLibs"
rm -rf "$jni"
for pair in arm64-v8a:aarch64-linux-android x86_64:x86_64-linux-android; do
  abi="${pair%%:*}"
  triple="${pair#*:}"
  mkdir -p "$jni/$abi"
  cp "$target/$triple/release/libtessera_mobile.so" "$jni/$abi/"
done
# The bindings are read from a build for this machine: the same interface.
cargo build --locked --manifest-path "$manifest" -p tessera-mobile-ffi --lib
cargo run -q --locked --manifest-path "$manifest" -p tessera-mobile-ffi \
  --features bindgen --bin uniffi-bindgen -- \
  generate --library "$target/debug/libtessera_mobile.so" --language kotlin \
  --no-format --out-dir "$here/app/src/main/java"
