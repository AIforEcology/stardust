#!/usr/bin/env bash
# Builds the Rust core (crates/stargrain-ffi) for Android and generates its Kotlin bindings.
# Run by Gradle before every build; needs cargo, cargo-ndk and ANDROID_NDK_HOME (or the NDK in
# ANDROID_HOME/ndk). Release builds default to the hosted Core, as the extension's store builds do.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
native="$here/../.."
profile="${1:-release}"
export STARDUST_API_BASE="${STARDUST_API_BASE:-https://core.aifore.org}"
if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -n "${ANDROID_HOME:-}" ]; then
  ANDROID_NDK_HOME="$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -1)"
  export ANDROID_NDK_HOME
fi
flag=(); [ "$profile" = "release" ] && flag=(--release)
cd "$native"
cargo ndk -t arm64-v8a -t x86_64 -P 29 -o "$here/app/build/rustJniLibs" build -p stargrain-ffi "${flag[@]}"
cargo run -q -p stargrain-ffi --features bindgen --bin uniffi-bindgen -- generate \
  --library "$here/app/build/rustJniLibs/arm64-v8a/libstargrain_ffi.so" \
  --language kotlin --config crates/stargrain-ffi/uniffi.toml \
  --out-dir "$here/app/build/generated/uniffi"
