#!/usr/bin/env bash
# Builds the engine for the Mac app: the static library and its Swift
# bindings, into target/swift. Takes the profile, "debug" or "release",
# in any case, so Xcode can pass $CONFIGURATION.
set -euo pipefail
cd "$(dirname "$0")/.."

# Xcode's environment (its SDK, deployment target and PATH) would make
# cargo rebuild everything and can break LAME's configure, so build
# exactly as a terminal would.
if [ -n "${XCODE_VERSION_ACTUAL:-}" ]; then
  exec env -i HOME="$HOME" USER="${USER:-}" TMPDIR="${TMPDIR:-/tmp}" \
    PATH="$HOME/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
    "$0" "${1:-debug}"
fi

profile=$(echo "${1:-debug}" | tr '[:upper:]' '[:lower:]')

# The app's deployment target, so LAME's C isn't built for a newer macOS
# than the app runs on. Its own target dir keeps plain cargo builds,
# which don't set it, from rebuilding LAME every time.
export MACOSX_DEPLOYMENT_TARGET=26.0
export CARGO_TARGET_DIR=target/engine
flags=()
rustflags=${RUSTFLAGS:-}
# A release is handed out, so the paths Rust keeps for error messages
# name the project and home folders generically rather than this Mac's.
if [ "$profile" = release ]; then
  flags=(--release)
  rustflags="$rustflags --remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=."
fi

RUSTFLAGS="$rustflags" cargo build -p bounce-ffi ${flags[@]+"${flags[@]}"}

out=target/swift
fresh=$(mktemp -d)
trap 'rm -rf "$fresh"' EXIT
cargo run -q -p bounce-ffi --bin uniffi-bindgen -- generate \
  --library "$CARGO_TARGET_DIR/$profile/libbounce_ffi.dylib" \
  --language swift \
  --out-dir "$fresh"
cp "$CARGO_TARGET_DIR/$profile/libbounce_ffi.a" "$fresh/"

# Only replace what changed, so Xcode doesn't recompile or relink for
# nothing.
mkdir -p "$out"
for file in "$fresh"/*; do
  name=$(basename "$file")
  cmp -s "$file" "$out/$name" || cp "$file" "$out/$name"
done
