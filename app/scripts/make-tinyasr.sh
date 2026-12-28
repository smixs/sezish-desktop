#!/bin/sh
# Rebuilds Vendor/CTinyAsr.xcframework from the vendored sources. Needs cargo;
# run it only after updating Vendor/tinyasr.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export MACOSX_DEPLOYMENT_TARGET=14.2
cargo build --release --features c-api --target aarch64-apple-darwin \
    --manifest-path Vendor/tinyasr/Cargo.toml --target-dir "$work/target"
mkdir "$work/headers"
cp Vendor/tinyasr/include/tinyasr.h Vendor/tinyasr/include/tinylid.h "$work/headers/"
cat > "$work/headers/module.modulemap" <<'MAP'
module CTinyAsr {
    header "tinyasr.h"
    header "tinylid.h"
    export *
}
MAP
cp "$work/target/aarch64-apple-darwin/release/libtinyasr.a" "$work/libtinyasr.a"
strip -S -x "$work/libtinyasr.a"
rm -rf Vendor/CTinyAsr.xcframework
xcodebuild -create-xcframework -library "$work/libtinyasr.a" -headers "$work/headers" \
    -output Vendor/CTinyAsr.xcframework
