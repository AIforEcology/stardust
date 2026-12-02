#!/usr/bin/env bash
# Builds the Rust core (crates/stargrain-ffi) for iPhone and the iOS Simulator as
# build/StargrainCoreFFI.xcframework, and generates its Swift bindings into build/generated.
# Release builds default to the hosted Core, as the extension's store builds do.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
native="$here/../.."
out="$here/build"
export STARDUST_API_BASE="${STARDUST_API_BASE:-https://core.aifore.org}"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cd "$native"
for t in aarch64-apple-ios aarch64-apple-ios-sim; do
  cargo build -p stargrain-ffi --release --target "$t"
done
# Bindings from the host build of the same crate (UniFFI reads the metadata from the library).
cargo build -p stargrain-ffi --release
rm -rf "$out/generated" "$out/headers" "$out/StargrainCoreFFI.xcframework"
mkdir -p "$out/generated" "$out/headers"
cargo run -q -p stargrain-ffi --features bindgen --bin uniffi-bindgen -- generate \
  --library target/release/libstargrain_ffi.dylib --language swift \
  --config crates/stargrain-ffi/uniffi.toml --out-dir "$out/generated"
cp "$out/generated/StargrainCoreFFI.h" "$out/headers/"
cp "$out/generated/StargrainCoreFFI.modulemap" "$out/headers/module.modulemap"
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libstargrain_ffi.a -headers "$out/headers" \
  -library target/aarch64-apple-ios-sim/release/libstargrain_ffi.a -headers "$out/headers" \
  -output "$out/StargrainCoreFFI.xcframework" >/dev/null
echo "built $out/StargrainCoreFFI.xcframework"
