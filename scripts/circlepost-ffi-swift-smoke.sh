#!/usr/bin/env bash
# Builds circlepost-ffi and runs the Swift smoke tests of its UniFFI bindings
# (rust/circlepost-ffi/swift-smoke) against the static library. Linux or macOS.
set -euo pipefail

crate="$(cd "$(dirname "$0")/../rust/circlepost-ffi" && pwd)"
cargo build --locked --lib --manifest-path "$crate/Cargo.toml"
# Link the static archive only: a shared library next to it would win.
target="${CARGO_TARGET_DIR:-$crate/../target}"
link="$target/swift-link"
rm -rf "$link" && mkdir -p "$link"
cp "$target/debug/libcirclepost_ffi.a" "$link/"
cd "$crate/swift-smoke"
if [ "$(uname -s)" = "Darwin" ]; then
  # codesign rejects test bundles on exFAT/FAT volumes (extended attributes),
  # so build the Swift side in a temporary directory on the system volume.
  scratch="$(mktemp -d)"
  trap 'rm -rf "$scratch"' EXIT
  swift test --scratch-path "$scratch" -Xlinker -L"$link"
else
  swift test -Xlinker -L"$link"
fi
