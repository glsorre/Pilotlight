#!/usr/bin/env bash
# Builds the Rust core and the Swift bindings into apple/Generated. Runs on macOS.
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=aarch64-apple-darwin
LIB_DIR=target/$TARGET/release
OUT=apple/Generated

rustup target add "$TARGET"
# Without "temperature": the App Store refuses the private functions that it needs.
cargo build --release -p pilotlight-core --target "$TARGET" --no-default-features --features update-check

rm -rf "$OUT" && mkdir -p "$OUT/headers"
cargo run --release -p pilotlight-core --features cli --bin uniffi-bindgen -- \
  generate --library "$LIB_DIR/libpilotlight_core.dylib" --language swift --out-dir "$OUT"

mv "$OUT/pilotlight_coreFFI.h" "$OUT/headers/"
# Xcode only picks up a module map with this exact name.
mv "$OUT/pilotlight_coreFFI.modulemap" "$OUT/headers/module.modulemap"

xcodebuild -create-xcframework \
  -library "$LIB_DIR/libpilotlight_core.a" -headers "$OUT/headers" \
  -output "$OUT/PilotlightCore.xcframework"
