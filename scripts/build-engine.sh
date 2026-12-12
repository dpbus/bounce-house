#!/usr/bin/env bash
# Builds the engine for the Mac app: the static library and its Swift
# bindings, into target/swift. Pass "release" for an optimized build.
set -euo pipefail
cd "$(dirname "$0")/.."

profile="${1:-debug}"
flags=()
[ "$profile" = release ] && flags=(--release)

cargo build -p bounce-ffi ${flags[@]+"${flags[@]}"}

out=target/swift
rm -rf "$out"
mkdir -p "$out"
cargo run -q -p bounce-ffi --bin uniffi-bindgen -- generate \
  --library "target/$profile/libbounce_ffi.dylib" \
  --language swift \
  --out-dir "$out"
cp "target/$profile/libbounce_ffi.a" "$out/"
